//! The completion table of a hosted handle: a fixed set of entries, each with a generation and one heap buffer, and the inbox of the requests that wait for the polling side. The state is plain: it holds no lock and reads no clock, so the handle's lock wraps it and every call takes the time it needs.
//!
//! Invariants owned by this module:
//!
//! - BOUNDED: the entries and their buffers are allocated at construction, and the free list, the inbox and the cancel list are threaded through the entries' own links, so no call allocates. A call that finds no free entry is refused `Busy` and changes nothing but the count of such refusals.
//! - ONE BUFFER: an entry's buffer stands in exactly one place: in its entry, at home or with a queued request; with a [`Lent`]; with the polling side, from the start of its request until the terminal it publishes or the start's return through [`Table::unstarted`] brings it back; in that published terminal while it stands unread; or in a [`Done`] a take removed. It moves between them and no call copies a byte of it. It comes home only as the buffer that left: each call that brings one back holds it to the address and the length the table recorded when it left. A buffer that stands with the polling side at a [`Table::discharge`] goes with that side and comes home no more.
//! - ONE TERMINAL: a request gets at most one terminal, from whichever comes first: the polling side's [`Table::publish`], which stores the terminal it is given, or one of the four calls in which the table builds one itself, a [`Table::take`] at or after the deadline, the polling side's [`Table::next`] at or after the deadline of a request that waits in its entry while admission is open, [`Table::stop`] and [`Table::contain`]. A put that still waits in its entry when a take, a turn or the stop builds its terminal ends `NotStarted`: no send call was offered a frame of it. A containment builds `Contained` for every request it ends, such a put among them. A terminal stays as it was stored or built; a result the polling side publishes behind it is dropped, and counted as [`Counters::late_results`] states. A cancel gives its request no terminal: it ends it unread.
//! - GENERATIONS: a [`Ticket`] names an entry and the entry's generation at the submit. [`Table::new`] starts every entry at generation 1, so no ticket it issues is all zero: the ticket of entry 0 at generation 0 names no request, and a take of it reads `Gone` and a cancel of it false. An entry takes another request only once its buffer is home, no [`Lent`] or [`Done`] of it is out and the polling side owes nothing for it: a request it started is published and reported retired, returned unstarted, or discharged behind its publication. Where a ticket named its generation, the generation then rises by one, and an entry whose last generation a ticket named takes no further request. So, where the polling side pairs each key with its own request's terminal, as "What the table trusts" states, no ticket reads the terminal of another request than its own.
//!
//! The handle's side calls [`Table::lend`], [`Table::put`], [`Table::submit`], [`Table::take`], [`Table::cancel`], [`Table::unlend`] and [`Table::release`]; the polling side calls [`Table::next`], [`Table::admitted`], [`Table::publish`], [`Table::retired`] and [`Table::unstarted`]; a rekey's caller calls [`Table::ask_rekey`] and then [`Table::rekey_answer`], and the polling side answers the rekey that [`Table::next`] handed it with [`Table::decide_rekey`], under the rules of the rekey's one place (`rekey_slot`); a stop calls [`Table::close`] and then [`Table::stop`], and behind them, once the polling side is gone with every start it held, [`Table::discharge`]; a containment calls [`Table::contain`]. The handle's lock reads [`Table::pending`] behind a call of either side that moved an entry into or out of a request with no terminal, and of every entry behind the stop and behind a containment.
//!
//! # What the table trusts
//!
//! The table checks the state of the entry a call names and no identity of the caller. A [`Ticket`], a [`Lent`] and a [`Done`] are valid with the table that issued them alone. A [`Lent`] or a [`Done`] that is dropped keeps its entry for the table's life, so the handle that wraps the table returns each one. For one [`Work::Start`] the polling side reports under its [`Started`] either the start unstarted, ahead of any admission, or at most one admission and then one publication with one retirement behind it. Each start bears the number of its dispatch, which no other start of the table bears, so a request that went back unstarted and starts again is another start: a report under the key of the start that went back names none. A report whose key names an earlier request of its entry, an earlier dispatch of its request, or an entry that does not owe that report, is refused and changes nothing. A [`Table::discharge`] ends what the polling side owes, on its caller's word that this side is gone: no entry owes a report behind it, so each one is refused. An admission answers the terminal's debt: the table takes one while the entry owes its terminal, a second admission of the same start among them, which replaces the stamp of the first. A call that brings a buffer back is held to the buffer that left, by the buffer's address and length as the table recorded them at the lend or at the start: a put, an unlend and a release of a [`Done`] that carries the buffer refuse another buffer ahead of any change and hand their token back, a published terminal that carries another buffer is refused as a report under a stale key is, and so is a returned start, which is also held to its entry's request and instants. A buffer moves and is never copied, so while it lives its address names it among the buffers that hold a byte. The comparison does not catch a buffer its holder freed and replaced by one of the same length at the same address, and buffers that hold no byte share one address: in a table whose caps are both zero a terminal swapped between two requests that are both with the polling side is taken as the named one's, as is a start swapped between two such requests that agree in their key, their request and their three instants, unless an admission was reported under the named key, which bars every return of a start there, and a [`Lent`] or a [`Done`] of another such table is told from this table's own by its entry's state alone. So is a [`Done`] that carries no buffer, in any table. A [`Ticket`] and a [`Started`] are plain values, which name whatever request stands at their entry and generation, a `Started` under the number of its dispatch. Each call's time is its caller's: the table compares it with a deadline alone, so the caller reads it at or after the `attempted_us` and the admission of every request the call can end. A build with debug assertions holds to the first of the two a put or a submit that queues its request, a turn that reaches the first queued request, an admission and a publication the table takes, and each terminal the table itself writes: such a call at a time before the attempt of the request it names stops by that name. A take that only reads is not held so, and neither is a put, a submit or a report the table refuses, or a turn that hands on a cancel.
//!
//! # What the late count rests on
//!
//! [`Counters::late_results`] counts a dropped publication of a sent invalidate that reads `Failed` and none that reads `Expired` or `Cancelled`, so it tells the first ending from the other two. Which of the three the request driver publishes rests on EVERY ACTIVATION IS SEEN of the driver's invariants: the engine's session table refuses a CHALLENGE that echoes a CONFIRM, so the driver misses no activation, and an invalidate sent to an endpoint before an activation of that endpoint's client, where it is still pending, is published `Failed` in the turn that takes that activation's READY. None of the three endings says whether the invalidate applied, and neither does the count.

use std::mem::replace;

use super::operation::{Limits, Outcome, Refusal, Request, Submit, Terminal, place_of};
use super::rekey_slot::{Decided, Rekey, RekeySlot, Rekeyed};

/// Names one request: its entry and the entry's generation at the submit. It is valid with the table that issued it alone: another table reads it as a ticket of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "a request's terminal, and with it its entry, is reached through its ticket alone"]
pub struct Ticket {
    pub entry: u32,
    pub generation: u64,
}

/// One entry's buffer, lent for writing ahead of a put, with the time of the call that lent it. It holds its entry until [`Table::put`] or [`Table::unlend`] of the table that lent it takes it; a dropped one keeps the entry for the table's life. Its `Debug` prints the buffer's length and no byte of it.
#[must_use = "a lent buffer holds its entry until a put or an unlend takes it"]
pub struct Lent {
    entry: u32,
    attempted_us: u64,
    buffer: Box<[u8]>,
}

impl std::fmt::Debug for Lent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lent")
            .field("entry", &self.entry)
            .field("attempted_us", &self.attempted_us)
            .field("room", &self.buffer.len())
            .finish()
    }
}

impl Lent {
    /// The buffer, metadata then body, of both caps. The table clears no buffer and tracks no write: what an earlier loan or request left stands in it, and a put sends the lengths it declares of it as they stand.
    pub fn buffer(&mut self) -> &mut [u8] {
        &mut self.buffer
    }

    /// The time of the call that lent the buffer.
    pub fn attempted_us(&self) -> u64 {
        self.attempted_us
    }
}

/// A request's terminal as a take removed it from the table, with its end time as [`Done::end_us`] reads it. It holds its entry until [`Table::release`] of the table it was taken from takes it; a dropped one keeps the entry for the table's life.
#[derive(Debug)]
#[must_use = "a taken terminal holds its entry until a release takes it"]
pub struct Done {
    entry: u32,
    /// Whether `terminal` holds the entry's buffer.
    carried: bool,
    terminal: Terminal,
    end_us: u64,
}

impl Done {
    /// The request's one terminal.
    pub fn terminal(&self) -> &Terminal {
        &self.terminal
    }

    /// The clock read behind the deciding turn, as the polling side published it; the terminal's own `decided_us` where the table built the terminal, in a take, in the stop, in a containment, or in a turn that found the request at its deadline unstarted.
    pub fn end_us(&self) -> u64 {
        self.end_us
    }
}

/// What a take of a ticket found.
#[derive(Debug)]
#[must_use = "a taken terminal holds its entry until a release takes it"]
pub enum Taken {
    /// The request has no terminal, and its deadline is later than the take.
    Pending { deadline_us: u64 },
    /// The request's terminal, which this take removed.
    Done(Done),
    /// The ticket names no request: its terminal was taken, it was cancelled, or its entry holds another generation.
    Gone,
}

/// Names one start of a request to the polling side: its entry and the entry's generation at the start, which are its ticket's, and the number of this dispatch, which no other start of the table bears. [`Table::next`] mints it, and the polling side's reports carry it back, so a report of an earlier request of the entry, or of an earlier dispatch of this request, names none. It is valid with the table that minted it alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Started {
    pub entry: u32,
    pub generation: u64,
    pub dispatch: u64,
}

/// One piece of work the table hands the polling side.
#[derive(Debug)]
pub enum Work {
    /// A queued request, which the polling side starts and answers with [`Table::publish`] and then [`Table::retired`], or returns with [`Table::unstarted`] where its driver does not take it.
    Start { started: Started, submit: Submit },
    /// The caller cancelled the request the polling side holds under `started`.
    Cancel { started: Started },
    /// A queued request reached its deadline unstarted: its terminal reads `Expired`, or `NotStarted` for a put, and its waiters are to be woken.
    Expired { entry: u32 },
    /// The rekey this turn claimed, behind every request queued ahead of it, which the polling side decides ahead of the work behind it and answers with [`Table::decide_rekey`].
    Rekey(Rekey),
}

/// One owned snapshot of the table's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    /// Entries that hold something: a loan, a request, its terminal, or what a request left to return. An entry that retired at its last generation is neither counted here nor free, and neither is one whose buffer went with the polling side at a [`Table::discharge`], once nothing else of its request stands, so the table's entries less this count can pass the entries a lend can take.
    pub entries_in_use: u32,
    /// The lends, puts and submits refused `Busy`, and no rekey. The count stands at its largest value once it reaches it, and so does the late count.
    pub busy: u64,
    /// Results the polling side published behind a terminal or a cancel, which were dropped, where a reply of the owner decided them. Three kinds of dropped result are not counted. One that reads `Expired`, `Cancelled`, `Stopped`, `Contained`, `NotStarted` or `OwnerUnavailable` is an ending that no reply of the owner decided: a deadline, a cancel, the runtime's stop, its containment, or an ending the driver wrote with no send call that reported a frame of the request taken. One that reads `Unknown` is left out whatever its request: the driver writes it for a put alone, which ended with no reply that told its outcome. A `Failed` get whose terminal names no deciding endpoint ended in the engine and by no reply: by its wait, where no answer came within its attempts, by its session's end, by a route that stopped admitting its session, or by its refusal of an object above the caps. Those are the engine's causes, apart from the cancel or the expiry here that came ahead of the publication and dropped it. Every other dropped result counts. A `Failed` sent invalidate is one of them, though its terminal names no endpoint: the activation of a later session decided it. For a sent invalidate the count tells a `Failed` publication from an `Expired` or a `Cancelled` one on the ground the module states, and says of none whether the invalidate applied.
    pub late_results: u64,
    /// The key epoch in force: the start's, and from then on that of the last rekey whose decision committed. It is written with [`rekeys_decided`](Self::rekeys_decided).
    pub key_epoch: u32,
    /// The rekeys a turn claimed whose decision is finished, the refused ones among them.
    pub rekeys_decided: u64,
}

/// Where an entry's request stands, as a ticket sees it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// No request a ticket names: the entry is free, lent, or waits for what its last request left to return.
    Idle,
    /// Submitted and waiting in the inbox, its buffer in the entry.
    Queued,
    /// With the polling side, its terminal unwritten.
    Driven,
    /// Its terminal stands unread, built by the table or stored by a publication.
    Ended,
}

/// What the polling side still owes an entry whose request it started.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Owed {
    Nothing,
    /// The request's terminal, which brings the buffer back, and then its retirement.
    Terminal,
    /// The report that the engine's request retired.
    Retirement,
}

/// The token of an entry that is out, which holds the entry until its own call brings it back.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hold {
    None,
    /// A [`Lent`], with the entry's buffer: no ticket names the entry, it holds no request and the polling side owes nothing for it.
    Lent,
    /// A [`Done`], which a take of the entry's ticketed request removed; it holds the entry's buffer where the terminal it took carried it.
    Taken,
}

/// One entry. Its fields are plain values beside the buffer and the terminal, so a call writes the fields it changes and moves no request as a whole.
struct Entry {
    generation: u64,
    /// Whether a ticket was issued at this generation; the entry's next request then takes the next one.
    ticketed: bool,
    /// The buffer while it stands in the entry: at home, and with a queued request until the polling side starts it.
    buffer: Option<Box<[u8]>>,
    /// The address and the length of the entry's buffer as it last left the entry, with a [`Lent`] or with the polling side; a call that brings a buffer back is held to both of them.
    out: (usize, usize),
    hold: Hold,
    owed: Owed,
    phase: Phase,
    /// Whether the entry stands in the cancel list.
    cancelled: bool,
    /// Whether the queued request stands ahead of a rekey that waits: set for each queued request at a rekey's ask and for a start that comes back, and cleared at each queueing. It is read for the inbox's first entry while a rekey waits, and means nothing else.
    ahead: bool,
    /// The entries before and after this one in the list it stands in.
    before: u32,
    after: u32,
    /// The number of the request's last dispatch, under which the polling side reports while the entry owes it a report; zero, which no dispatch bears, once a start went back. Behind a retirement the number stays, and the entry owes nothing under it.
    dispatch: u64,
    /// The request and its instants, from its queueing on.
    key: [u8; 32],
    request: Request,
    intended_us: u64,
    attempted_us: u64,
    deadline_us: u64,
    /// The time of the turn that admitted the request, once the polling side reported it. A terminal the table builds carries it, and while it stands the request's start returns through [`Table::unstarted`] no more.
    admitted_us: Option<u64>,
    /// The unread terminal, the clock read behind its deciding turn, and whether it holds the entry's buffer.
    terminal: Option<Terminal>,
    end_us: u64,
    carried: bool,
}

/// No entry: the end of a list.
const NONE: u32 = u32::MAX;

/// A list of entries in order, threaded through their own links. An entry stands in at most one of the table's lists at a time: free, queued, or cancelled with the polling side untold.
struct List {
    head: u32,
    tail: u32,
}

impl List {
    const EMPTY: Self = Self {
        head: NONE,
        tail: NONE,
    };

    fn is_empty(&self) -> bool {
        self.head == NONE
    }

    /// Appends `at`, which stands in no list.
    fn push(&mut self, entries: &mut [Entry], at: u32) {
        (entries[at as usize].before, entries[at as usize].after) = (self.tail, NONE);
        match self.tail {
            NONE => self.head = at,
            tail => entries[tail as usize].after = at,
        }
        self.tail = at;
    }

    /// Puts `at`, which stands in no list, first.
    fn push_first(&mut self, entries: &mut [Entry], at: u32) {
        (entries[at as usize].before, entries[at as usize].after) = (NONE, self.head);
        match self.head {
            NONE => self.tail = at,
            head => entries[head as usize].before = at,
        }
        self.head = at;
    }

    /// Takes out `at`, which stands in this list.
    fn unlink(&mut self, entries: &mut [Entry], at: u32) {
        let (before, after) = (entries[at as usize].before, entries[at as usize].after);
        match before {
            NONE => self.head = after,
            before => entries[before as usize].after = after,
        }
        match after {
            NONE => self.tail = before,
            after => entries[after as usize].before = before,
        }
    }

    /// Takes out the first entry.
    fn pop(&mut self, entries: &mut [Entry]) -> Option<u32> {
        let first = self.head;
        (first != NONE).then(|| {
            self.unlink(entries, first);
            first
        })
    }
}

/// The completion table: see the module's invariants.
pub struct Table {
    limits: Limits,
    entries: Box<[Entry]>,
    /// The free entries, each freed one last; a lend takes the first. The loan a refused [`Table::submit`] took goes back first, where that call's lend found it.
    free: List,
    /// The queued entries as a turn starts them: each one whose start [`Table::unstarted`] returned, the last returned first, and behind them the others in submit order.
    inbox: List,
    /// The entries whose driven request the caller cancelled, until the polling side takes the notice.
    cancels: List,
    /// The one place for a rekey, whose module states its rules.
    rekey: RekeySlot,
    /// `None` means admission is open. A close or the stop sets `Stopped` only while admission is open. A containment sets `Contained` and takes precedence over `Stopped` for lend, put and submit refusals and for a rekey's.
    closed: Option<Refusal>,
    /// The dispatches handed out: each start bears the next number, from 1.
    dispatched: u64,
    in_use: u32,
    busy: u64,
    late_results: u64,
    /// A negative control's planted defect.
    #[cfg(any(test, kani))]
    plant: Option<Plant>,
}

/// A deliberate defect a negative control plants in a table, one at a time, in test and checker builds alone.
#[cfg(any(test, kani))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Plant {
    /// A ticket reaches its entry's request whatever generation it names.
    Forgetful,
    /// A start that returns behind its request's end leaves its entry in use.
    #[cfg(test)]
    ReturnKept,
    /// A loan that comes back is not held to the place its buffer left from.
    #[cfg(test)]
    LoanUnplaced,
    /// An admission reads as applied and is stamped only while its request is driven, so a start whose admission was reported behind a cancel, a take at the deadline, the stop or a containment goes back.
    #[cfg(test)]
    StampDrivenAlone,
}

impl Entry {
    /// Holds a call at `now_us` to the attempt of the request this entry holds, in builds with debug assertions: the table reads no clock, its callers read one that does not run back, and a request's attempt is read ahead of every call that names the request. A put or a submit that queues its request, a turn that reaches the first queued request, an admission and a publication the table takes, and each terminal the table itself writes are held so; a take that only reads is not, and neither is a put, a submit or a report the table refuses, or a turn that hands on a cancel.
    fn timed(&self, now_us: u64) {
        debug_assert!(
            now_us >= self.attempted_us,
            "a call's time stands before its request's attempt"
        );
    }

    /// Whether the entry holds a put that waits in it, started by no polling turn: no send call was offered a frame of it, so a terminal the table writes for it reads `NotStarted`.
    fn holds_unstarted_put(&self) -> bool {
        self.phase == Phase::Queued && matches!(self.request, Request::Put { .. })
    }

    /// A free entry at `generation` with a buffer of `room` bytes at home.
    fn free(room: usize, generation: u64) -> Self {
        Self {
            generation,
            ticketed: false,
            buffer: Some(vec![0; room].into_boxed_slice()),
            out: (0, 0),
            hold: Hold::None,
            owed: Owed::Nothing,
            phase: Phase::Idle,
            cancelled: false,
            ahead: false,
            before: NONE,
            after: NONE,
            dispatch: 0,
            key: [0; 32],
            request: Request::Get,
            intended_us: 0,
            attempted_us: 0,
            deadline_us: 0,
            admitted_us: None,
            terminal: None,
            end_us: 0,
            carried: false,
        }
    }
}

/// The bytes the allocator is asked for one entry's record, the entry's fixed fields beside its buffer: the size this build gives the record. A caller that charges the table's memory counts it once for each entry, beside each entry's buffer of both caps.
pub(crate) const RECORD_BYTES: usize = size_of::<Entry>();

impl Table {
    /// A table of `entries` free entries at generation 1, each with a buffer of both caps of `limits`; with that first generation no ticket of the table is all zero. It makes one allocation for the entries' records, `RECORD_BYTES` each, and one for each entry's buffer of both caps, each only where it holds a byte: the table forms no product of them and charges no budget, so its caller bounds the total.
    pub fn new(entries: u32, limits: Limits) -> Self {
        Self::starting_at(entries, limits, 1)
    }

    /// [`new`](Self::new) with every entry at `generation`.
    pub(super) fn starting_at(entries: u32, limits: Limits, generation: u64) -> Self {
        let room = limits.metadata_cap as usize + limits.body_cap as usize;
        let mut table = Self {
            limits,
            entries: (0..entries)
                .map(|_| Entry::free(room, generation))
                .collect(),
            free: List::EMPTY,
            inbox: List::EMPTY,
            cancels: List::EMPTY,
            rekey: RekeySlot::new(0),
            closed: None,
            dispatched: 0,
            in_use: 0,
            busy: 0,
            late_results: 0,
            #[cfg(any(test, kani))]
            plant: None,
        };
        for at in 0..entries {
            table.free.push(&mut table.entries, at);
        }
        table
    }

    /// This table for a runtime whose clients hold their key at `key_epoch`, which the counters read until a rekey commits; [`new`](Self::new) gives a table at key epoch 0.
    pub(crate) fn at_key_epoch(mut self, key_epoch: u32) -> Self {
        self.rekey = RekeySlot::new(key_epoch);
        self
    }

    /// The entries the table holds, free or not.
    pub fn entries(&self) -> u32 {
        self.entries.len() as u32
    }

    /// The generation and the deadline of the request entry `at` holds with no terminal written, queued or driven: the request whose ticket a [`take`](Self::take) ahead of that deadline answers `Pending`. `None` for an entry that holds no such request. It writes nothing.
    ///
    /// # Panics
    ///
    /// For an `at` past the table's entries.
    pub(crate) fn pending(&self, at: u32) -> Option<(u64, u64)> {
        let entry = &self.entries[at as usize];
        matches!(entry.phase, Phase::Queued | Phase::Driven)
            .then_some((entry.generation, entry.deadline_us))
    }

    /// Reserves a free entry and lends its buffer at `now_us`, the time of the caller's call.
    ///
    /// # Errors
    ///
    /// `Stopped` once admission is closed, or `Contained` where a containment closed it or came behind the close; then `Busy` for a table with no free entry, which the counters count. A refusal changes nothing else.
    pub fn lend(&mut self, now_us: u64) -> Result<Lent, Refusal> {
        if let Some(cause) = self.closed_by() {
            return Err(cause);
        }
        let Some(at) = self.free.pop(&mut self.entries) else {
            self.busy = self.busy.saturating_add(1);
            return Err(Refusal::Busy);
        };
        self.in_use += 1;
        let entry = &mut self.entries[at as usize];
        entry.hold = Hold::Lent;
        // ONE BUFFER: a free entry's buffer is home.
        let buffer = entry.buffer.take().expect("a free entry holds its buffer");
        entry.out = place_of(&buffer);
        Ok(Lent {
            entry: at,
            attempted_us: now_us,
            buffer,
        })
    }

    /// Returns a lent buffer unused; its entry is free again, last among the free ones.
    ///
    /// # Errors
    ///
    /// `lent` itself, whole, with this table unchanged: for a [`Lent`] that fails the table's check, as one of another table can. The check reads the entry's state and the buffer's place: it accepts a `Lent` whose entry stands lent in this table and whose buffer has the address and the length this table recorded at that lend. The table that issued it still takes it. In a table whose buffers hold no byte every buffer has one place, so the check accepts a `Lent` of another such table at an entry that stands lent here.
    pub fn unlend(&mut self, lent: Lent) -> Result<(), Lent> {
        let at = self.home(lent)?;
        self.settle(at);
        Ok(())
    }

    /// Queues `request` for `key` with the lent buffer at `now_us`, the time of the caller's call; the request's `attempted_us` is the time of the call that lent the buffer.
    ///
    /// # Errors
    ///
    /// `lent` itself, whole, with this table unchanged, as [`unlend`](Self::unlend) hands it back, for a [`Lent`] that fails the check that call states: the loan is held to its entry ahead of every other test and ahead of any move of its buffer. Behind that, inside: `Stopped` once admission is closed, or `Contained` once the table is contained; then `Invalid` as [`Limits::admits`] judges the request at `now_us`. Such a refusal returns the buffer to its entry, which is free again, last among the free ones, at the generation it had: no ticket names it.
    pub fn put(
        &mut self,
        lent: Lent,
        key: [u8; 32],
        request: Request,
        intended_us: u64,
        deadline_us: u64,
        now_us: u64,
    ) -> Result<Result<Ticket, Refusal>, Lent> {
        let (room, attempted_us) = (lent.buffer.len(), lent.attempted_us);
        let at = self.home(lent)?;
        let refused = match self.closed_by() {
            None if !(self.limits).takes(request, room, deadline_us, now_us) => {
                Some(Refusal::Invalid)
            }
            closed => closed,
        };
        if let Some(cause) = refused {
            self.settle(at);
            return Ok(Err(cause));
        }
        let entry = &mut self.entries[at as usize];
        (entry.key, entry.request) = (key, request);
        (entry.intended_us, entry.attempted_us) = (intended_us, attempted_us);
        (entry.deadline_us, entry.admitted_us) = (deadline_us, None);
        entry.timed(now_us);
        (entry.phase, entry.ahead) = (Phase::Queued, false);
        entry.ticketed = true;
        let generation = entry.generation;
        self.inbox.push(&mut self.entries, at);
        Ok(Ok(Ticket {
            entry: at,
            generation,
        }))
    }

    /// Queues a get or an invalidate of `key` with a free entry's own buffer at `now_us`, the time of the caller's call: a [`lend`](Self::lend) and a [`put`](Self::put) in one call. A put's bytes are the caller's to write, so a put goes through a lent buffer.
    ///
    /// # Errors
    ///
    /// As [`lend`](Self::lend) refuses, `Stopped` or `Contained` and then `Busy`; then `Invalid` for a put, and for a get or an invalidate as [`put`](Self::put) judges it. A refusal changes no request, no generation and no entry's place among the free ones; a `Busy` one is counted.
    pub fn submit(
        &mut self,
        key: [u8; 32],
        request: Request,
        intended_us: u64,
        deadline_us: u64,
        now_us: u64,
    ) -> Result<Ticket, Refusal> {
        let lent = self.lend(now_us)?;
        let at = lent.entry;
        let queued = match request {
            Request::Put { .. } => self.unlend(lent).map(|()| Err(Refusal::Invalid)),
            _ => self.put(lent, key, request, intended_us, deadline_us, now_us),
        };
        // ONE BUFFER: the loan is this call's own lend, which nothing stood between, so it is its entry's.
        let queued = queued.expect("a loan returns to the table that lent it");
        if queued.is_err() {
            // The refused loan was freed last among the free entries; it goes back first, where this call's lend found it.
            self.free.unlink(&mut self.entries, at);
            self.free.push_first(&mut self.entries, at);
        }
        queued
    }

    /// Reads and removes the terminal of `ticket`'s request at `now_us`. A request with no terminal at or after its deadline gets one here, stamped `now_us`, and that terminal is returned: `Expired`, or `NotStarted` for a put that still waits in its entry. A queued request never starts, and a driven one's later result is dropped.
    pub fn take(&mut self, ticket: Ticket, now_us: u64) -> Taken {
        let Some(entry) = self.named(ticket) else {
            return Taken::Gone;
        };
        let (at, deadline_us) = (ticket.entry, entry.deadline_us);
        if entry.phase != Phase::Ended {
            if now_us < deadline_us {
                return Taken::Pending { deadline_us };
            }
            let outcome = match entry.holds_unstarted_put() {
                true => Outcome::NotStarted,
                false => Outcome::Expired,
            };
            self.end(at, outcome, now_us);
        }
        let entry = &mut self.entries[at as usize];
        // ONE TERMINAL: an ended request holds its terminal until this take or a cancel removes it, and each of them leaves the request idle, which no ticket names.
        let terminal = (entry.terminal.take()).expect("an ended request holds its terminal");
        (entry.phase, entry.hold) = (Phase::Idle, Hold::Taken);
        Taken::Done(Done {
            entry: at,
            carried: entry.carried,
            terminal,
            end_us: entry.end_us,
        })
    }

    /// Returns a taken terminal. Once the polling side owes nothing for its request, its entry is free again at its next generation, or leaves use where the request's ticket named its last generation; where a [`discharge`](Self::discharge) left its buffer with the polling side, it leaves the count of entries in use and is not free.
    ///
    /// # Errors
    ///
    /// `done` itself, whole, with this table unchanged: for a [`Done`] that fails the table's check, as one of another table can. The check reads the entry's state, the entry's record of whether its terminal carried the buffer, and the place of a buffer the `Done` carries: it accepts a `Done` whose entry stands taken in this table, whose terminal carried the buffer exactly where this `Done` carries one, and whose buffer, where it carries one, has the address and the length the table recorded when that buffer left. The table that issued it still takes it. The entry's state and that record alone accept a `Done` that carries no buffer and, in a table whose buffers hold no byte, one of another such table that carries its buffer.
    pub fn release(&mut self, done: Done) -> Result<(), Done> {
        // ONE BUFFER: a taken terminal that carries the buffer left none in its entry and brings back the one its publication was held to.
        let paired = (self.entries.get_mut(done.entry as usize))
            .filter(|entry| entry.hold == Hold::Taken && entry.carried == done.carried)
            .filter(|entry| !done.carried || done.terminal.stands_at(entry.out));
        let Some(entry) = paired else {
            return Err(done);
        };
        if done.carried {
            entry.buffer = Some(done.terminal.into_buffer());
        }
        entry.hold = Hold::None;
        self.settle(done.entry);
        Ok(())
    }

    /// Cancels `ticket`'s request and returns whether this call did: true for a request whose terminal no take removed and no earlier call cancelled. A queued request never starts; a driven one ends with the polling side, unread: [`next`](Self::next) hands its cancel on, unless the request's retirement, the return of its start, the stop, a containment or a [`discharge`](Self::discharge) comes first and drops the notice; an unread terminal is discarded, and the buffer it carries goes home.
    pub fn cancel(&mut self, ticket: Ticket) -> bool {
        let Some(entry) = self.named(ticket) else {
            return false;
        };
        let at = ticket.entry;
        match replace(&mut entry.phase, Phase::Idle) {
            Phase::Queued => self.inbox.unlink(&mut self.entries, at),
            Phase::Driven => {
                entry.cancelled = true;
                self.cancels.push(&mut self.entries, at);
            }
            Phase::Ended => {
                if let Some(terminal) = entry.terminal.take()
                    && entry.carried
                {
                    entry.buffer = Some(terminal.into_buffer());
                }
            }
            // A ticket names its entry only while the entry's request is queued, driven or ended.
            Phase::Idle => unreachable!("a ticket names no idle entry"),
        }
        self.settle(at);
        true
    }

    /// Whether the polling side has something to take: a cancel, a queued request, a rekey that waits for its claim, or the close of admission.
    pub fn waiting(&self) -> bool {
        self.closed.is_some()
            || !self.cancels.is_empty()
            || !self.inbox.is_empty()
            || self.rekey.waits()
    }

    /// The next piece of work for the polling side's turn at `now_us`, one a call: each cancel, then the queued requests, each one that [`unstarted`](Self::unstarted) returned ahead of the others, the last returned first, and then each other in submit order. A rekey that waits is handed out as [`Work::Rekey`] in its place among the queued requests: behind each one queued ahead of its ask, and ahead of each later one. A queued request that a call reaches at or after its deadline never starts: the call builds its terminal, stamped `now_us`, `Expired`, or `NotStarted` for a put, and hands its entry on as [`Work::Expired`]. Once admission is closed it hands out cancels alone and builds no terminal: a queued request starts no more and ends at a take at or after its deadline, or at the stop or a containment, and a rekey no turn claimed is claimed no more. Each start bears the next dispatch number, by a checked addition; a table that handed out the last one starts no further request, and a queued one then ends at its deadline, here or at a take, or at the stop or a containment.
    #[must_use = "a start that is dropped keeps its entry and its buffer for the table's life"]
    pub fn next(&mut self, now_us: u64) -> Option<Work> {
        if let Some(at) = self.cancels.pop(&mut self.entries) {
            let entry = &mut self.entries[at as usize];
            entry.cancelled = false;
            let started = Started {
                entry: at,
                generation: entry.generation,
                dispatch: entry.dispatch,
            };
            return Some(Work::Cancel { started });
        }
        let at = self.inbox.head;
        // Behind the close the stop or a containment ends what is queued, with each buffer in its entry.
        if self.closed.is_some() {
            return None;
        }
        // ORDERED WITH THE SUBMITS: the rekey that waits is handed out once the inbox's first request is none of those that stand ahead of it.
        if self.rekey.waits()
            && !(at != NONE && self.entries[at as usize].ahead)
            && let Some(rekey) = self.rekey.claim(now_us)
        {
            return Some(Work::Rekey(rekey));
        }
        if at == NONE {
            return None;
        }
        let entry = &mut self.entries[at as usize];
        entry.timed(now_us);
        if now_us >= entry.deadline_us {
            let outcome = match entry.holds_unstarted_put() {
                true => Outcome::NotStarted,
                false => Outcome::Expired,
            };
            self.end(at, outcome, now_us);
            return Some(Work::Expired { entry: at });
        }
        // A start bears a dispatch number that no earlier start of the table bore; behind the last one the request stays queued.
        let dispatch = self.dispatched.checked_add(1)?;
        self.dispatched = dispatch;
        // ONE BUFFER: a queued request's buffer stands in its entry.
        let buffer = (entry.buffer.take()).expect("a queued entry holds its buffer");
        (entry.owed, entry.phase) = (Owed::Terminal, Phase::Driven);
        (entry.out, entry.dispatch) = (place_of(&buffer), dispatch);
        let submit = Submit {
            key: entry.key,
            request: entry.request,
            intended_us: entry.intended_us,
            attempted_us: entry.attempted_us,
            deadline_us: entry.deadline_us,
            buffer,
        };
        let started = Started {
            entry: at,
            generation: entry.generation,
            dispatch,
        };
        self.inbox.unlink(&mut self.entries, at);
        Some(Work::Start { started, submit })
    }

    /// Records `admitted_us`, the time of the turn whose engine call admitted the request the polling side holds under `started`, while the entry owes that request's terminal: a terminal the table builds behind the report carries it, and the start is the driver's and goes back through [`unstarted`](Self::unstarted) no more. A terminal the polling side publishes carries the admission the polling side gave it, whatever was reported here. A take at the deadline, a cancel, the stop or a containment can come ahead of the report, which is recorded behind each of them as well; a terminal the table built ahead of the report stays as built. Returns whether it applied: false, with no stamp written, for a key that names no start its entry holds and for an entry that owes no terminal.
    pub fn admitted(&mut self, started: Started, admitted_us: u64) -> bool {
        #[cfg(test)]
        let driven_alone = self.plant == Some(Plant::StampDrivenAlone);
        let Some(entry) = self.started(started, Owed::Terminal) else {
            return false;
        };
        #[cfg(test)]
        if driven_alone && entry.phase != Phase::Driven {
            return true;
        }
        entry.timed(admitted_us);
        entry.admitted_us = Some(admitted_us);
        true
    }

    /// Publishes `terminal`, the polling side's one answer to the request it holds under `started`, with `end_us`, the clock read behind the deciding turn.
    ///
    /// `Ok(true)` says that this call stored `terminal` as the request's terminal, so the entry's waiters are to be woken. `Ok(false)` says that a terminal the table built first, or a cancel, came ahead: the result is dropped, counted as [`Counters::late_results`] states, and its buffer goes home. Neither says whether an earlier terminal stands unread.
    ///
    /// # Errors
    ///
    /// `terminal` itself, whole, for a key that names no start its entry holds, for an entry that owes no terminal, and for a terminal that carries another buffer than the one its request was started with: nothing changed, nothing is counted, and the buffer the terminal holds stays with the polling side.
    pub fn publish(
        &mut self,
        started: Started,
        terminal: Terminal,
        end_us: u64,
    ) -> Result<bool, Terminal> {
        let owing =
            (self.started(started, Owed::Terminal)).filter(|entry| terminal.stands_at(entry.out));
        let Some(entry) = owing else {
            return Err(terminal);
        };
        entry.timed(end_us);
        entry.owed = Owed::Retirement;
        if entry.phase == Phase::Driven {
            (entry.phase, entry.end_us, entry.carried) = (Phase::Ended, end_us, true);
            entry.terminal = Some(terminal);
            return Ok(true);
        }
        // The result is dropped, and it counts as late where a reply of the owner decided it. `Counters::late_results` states that rule, and the arms here follow its kinds. Each outcome is named, so an outcome the driver gains is classed here before it builds.
        #[deny(
            clippy::wildcard_enum_match_arm,
            reason = "an outcome that falls to a wildcard is counted or left out unread"
        )]
        let undecided = match terminal.outcome {
            Outcome::Expired
            | Outcome::Cancelled
            | Outcome::Stopped
            | Outcome::Contained
            | Outcome::NotStarted
            | Outcome::OwnerUnavailable
            | Outcome::Unknown => true,
            Outcome::Failed => entry.request == Request::Get && terminal.endpoint.is_none(),
            Outcome::Complete
            | Outcome::Missing
            | Outcome::Published
            | Outcome::Acknowledged
            | Outcome::Pressure => false,
        };
        entry.buffer = Some(terminal.into_buffer());
        self.late_results = (self.late_results).saturating_add(u64::from(!undecided));
        Ok(false)
    }

    /// Records that the engine's request behind the terminal published under `started` retired. Once the request's terminal was taken and returned, or discarded, the entry is free again at its next generation, or leaves use where the request's ticket named its last generation. Returns whether it applied: false, with nothing changed, for a key that names no start its entry holds and for an entry that owes no retirement, as one whose terminal is not published or whose retirement was reported before.
    #[must_use = "a retirement the table refused freed no entry"]
    pub fn retired(&mut self, started: Started) -> bool {
        let Some(entry) = self.started(started, Owed::Retirement) else {
            return false;
        };
        let at = started.entry;
        entry.owed = Owed::Nothing;
        // A cancel the polling side never took names a request that is gone; the entry's next request is another.
        if replace(&mut entry.cancelled, false) {
            self.cancels.unlink(&mut self.entries, at);
        }
        self.settle(at);
        true
    }

    /// Takes back the request [`next`](Self::next) handed out under `started`, which the polling side's driver did not take, with its buffer; the polling side owes nothing more for it, and the number of that dispatch names no start from here on. A request that is still pending waits in its entry again, first among the queued requests, also where it returns at or after its deadline. It starts again, under another dispatch number, when a turn of the open table reaches it ahead of its deadline, behind the cancels and behind each start returned after it. Where the table builds its terminal first, it ends as a request that never started: `Expired` in a take or a turn of the open table at or after its deadline, `Stopped` in the stop, `NotStarted` for a put in each, and `Contained` in a containment. One that a take at the deadline, a cancel, the stop or a containment ended meanwhile stays ended.
    ///
    /// # Errors
    ///
    /// `submit` itself, whole, with nothing changed: for a key that names no start its entry holds; for an entry whose start is not out; for a start whose admission was reported, which the driver took; and for a submit that is not the start's own by its key, its request, one of its three instants or its buffer.
    pub fn unstarted(&mut self, started: Started, submit: Submit) -> Result<(), Submit> {
        let owing = (self.started(started, Owed::Terminal))
            .filter(|entry| entry.admitted_us.is_none())
            .filter(|entry| (entry.key, entry.request) == (submit.key, submit.request))
            .filter(|entry| {
                (entry.intended_us, entry.attempted_us, entry.deadline_us)
                    == (submit.intended_us, submit.attempted_us, submit.deadline_us)
            })
            .filter(|entry| entry.out == place_of(&submit.buffer));
        let Some(entry) = owing else {
            return Err(submit);
        };
        let at = started.entry;
        // ONE BUFFER: a start's buffer is its entry's own, and it comes home with the request.
        (entry.owed, entry.buffer) = (Owed::Nothing, Some(submit.buffer));
        entry.dispatch = 0;
        if entry.phase == Phase::Driven {
            // ORDERED WITH THE SUBMITS: the request was started, so it was queued ahead of a rekey that waits.
            (entry.phase, entry.ahead) = (Phase::Queued, true);
            self.inbox.push_first(&mut self.entries, at);
            return Ok(());
        }
        // The request ended while its start was out; a cancel the polling side never took goes with it.
        if replace(&mut entry.cancelled, false) {
            self.cancels.unlink(&mut self.entries, at);
        }
        #[cfg(test)]
        if self.plant == Some(Plant::ReturnKept) {
            return Ok(());
        }
        self.settle(at);
        Ok(())
    }

    /// Closes admission: every later lend, put and submit, and every later ask of a rekey, is refused `Stopped`, or `Contained` where the table is contained. A request the polling side holds goes on; a queued one starts no more and ends at a take at or after its deadline, or at the stop or a containment.
    pub fn close(&mut self) {
        self.closed.get_or_insert(Refusal::Stopped);
    }

    /// Whether admission is closed.
    pub fn closed(&self) -> bool {
        self.closed.is_some()
    }

    /// The cause a closed table refuses a lend, a put, a submit and the ask of a rekey with: `Contained` once the table is contained, `Stopped` behind a close alone, and `None` while admission is open.
    pub fn closed_by(&self) -> Option<Refusal> {
        self.closed
    }

    /// Closes admission and ends every request that has no terminal, stamped `now_us`: `Stopped`, the stop's outcome, or `NotStarted` for a put that still waits in its entry. Its caller calls it behind a proven stop alone: the table checks no proof. A terminal that stands unread, stored by a publication or built here before, stays readable, a [`Lent`] and a [`Done`] stay valid, and the polling side is handed no further work.
    pub fn stop(&mut self, now_us: u64) {
        self.close();
        self.end_pending(now_us, |entry| match entry.holds_unstarted_put() {
            true => Outcome::NotStarted,
            false => Outcome::Stopped,
        });
    }

    /// Contains the table: closes admission, so that every later lend, put and submit, and every later ask of a rekey, is refused `Contained`, behind a close as well, and ends every request that has no terminal `Contained`, stamped `now_us`. A put that still waits in its entry ends so too: a containment says that the runtime is held, and names no request's own ending. Written terminals stay readable, a [`Lent`] and a [`Done`] stay valid, and the polling side is handed no further work. A second call finds no request to end.
    pub fn contain(&mut self, now_us: u64) {
        self.closed = Some(Refusal::Contained);
        self.end_pending(now_us, |_| Outcome::Contained);
    }

    /// Drops each cancel the polling side has not taken and ends every request that has no terminal with the outcome `outcome` gives its entry, stamped `now_us`. Its caller has closed admission.
    fn end_pending(&mut self, now_us: u64, outcome: impl Fn(&Entry) -> Outcome) {
        while let Some(at) = self.cancels.pop(&mut self.entries) {
            self.entries[at as usize].cancelled = false;
        }
        for at in 0..self.entries() {
            let entry = &self.entries[at as usize];
            if !matches!(entry.phase, Phase::Queued | Phase::Driven) {
                continue;
            }
            let outcome = outcome(entry);
            self.end(at, outcome, now_us);
        }
    }

    /// Discharges what the polling side owes every entry, for a polling side that is gone with each start it held: it reports no more, so an entry it owed a terminal or a retirement is owed nothing from here on, a report under any start's key is refused, and a cancel it never took goes with it. An entry that was owed its retirement alone has its buffer, at home or in its terminal, and is free again once nothing else of its request stands, as behind the retirement. An entry that was owed its terminal lost its buffer with the polling side: it takes no further request, and it leaves the count of entries in use at once where its request is gone, or else where its terminal is taken and returned, or discarded by a cancel. The call writes no terminal and moves no entry into or out of a request with no terminal: a request that is still driven stays pending, and ends at its deadline, by a take, or by a cancel, whose notice a later turn still hands on. Its caller calls it once, behind [`stop`](Self::stop), where the polling side is joined and its driver dropped, which is what makes the call sound: the table checks neither. The hosted runtime makes the call behind a proven stop of its port alone, by its own rule that a stop which proved nothing contains the table and ends no debt.
    pub fn discharge(&mut self) {
        for at in 0..self.entries() {
            let entry = &mut self.entries[at as usize];
            // An entry that was owed nothing is settled already, or waits for its caller alone.
            if replace(&mut entry.owed, Owed::Nothing) == Owed::Nothing {
                continue;
            }
            if replace(&mut entry.cancelled, false) {
                self.cancels.unlink(&mut self.entries, at);
            }
            self.settle(at);
        }
    }

    /// Asks for `rekey` by `deadline_us`, ordered behind every queued request. The caller reads its answer with [`rekey_answer`](Self::rekey_answer), until that gives one.
    ///
    /// # Errors
    ///
    /// The answer of an ask that no turn will claim, with nothing changed: `Refused` with `Stopped` once admission is closed, or `Contained` once the table is contained, then with `Busy` while another rekey holds the slot. No counter counts it.
    pub fn ask_rekey(&mut self, rekey: Rekey, deadline_us: u64) -> Result<(), Rekeyed> {
        if let Some(cause) = self.closed_by() {
            return Err(Rekeyed::unclaimed(cause));
        }
        if !self.rekey.ask(rekey, deadline_us) {
            return Err(Rekeyed::unclaimed(Refusal::Busy));
        }
        // ORDERED WITH THE SUBMITS: each request the inbox holds now stands ahead of the rekey.
        let mut at = self.inbox.head;
        while at != NONE {
            let entry = &mut self.entries[at as usize];
            (entry.ahead, at) = (true, entry.after);
        }
        Ok(())
    }

    /// The answer to the rekey its caller asked by `deadline_us`, read at `now_us`; `None` while the caller waits on. An answer is read once and ends the caller's interest: a rekey no turn claimed is withdrawn with it and never starts.
    ///
    /// # Panics
    ///
    /// Where the caller has no rekey in the slot.
    pub fn rekey_answer(&mut self, now_us: u64, deadline_us: u64) -> Option<Rekeyed> {
        self.rekey.answer(now_us, deadline_us, self.closed)
    }

    /// Finishes the decision of the rekey that [`next`](Self::next) handed out: the counters show it from here on.
    ///
    /// # Panics
    ///
    /// Where the polling side holds no claimed rekey.
    pub fn decide_rekey(&mut self, decided: Decided) {
        self.rekey.decide(decided);
    }

    /// Whether a caller waits for its rekey's answer.
    pub fn rekey_awaited(&self) -> bool {
        self.rekey.awaited()
    }

    /// An owned snapshot of the counters.
    pub fn counters(&self) -> Counters {
        let (key_epoch, rekeys_decided) = self.rekey.counts();
        Counters {
            entries_in_use: self.in_use,
            busy: self.busy,
            late_results: self.late_results,
            key_epoch,
            rekeys_decided,
        }
    }

    /// ONE BUFFER: takes the buffer of `lent` back into its entry, which then stands under no hold, and returns the entry. It is the one place that checks and stores a returned loan: an entry lent here is held under no ticket, with no request and nothing owed, so an entry under any other hold, one held by its taken terminal among them, was lent by another table or by none; and the buffer that comes home is the one the lend took out, by its address and its length.
    ///
    /// # Errors
    ///
    /// `lent` itself, whole, with nothing changed.
    fn home(&mut self, lent: Lent) -> Result<u32, Lent> {
        let paired = (self.entries.get_mut(lent.entry as usize)).filter(|entry| {
            let placed = entry.out == place_of(&lent.buffer);
            #[cfg(test)]
            let placed = placed || self.plant == Some(Plant::LoanUnplaced);
            entry.hold == Hold::Lent && placed
        });
        let Some(entry) = paired else {
            return Err(lent);
        };
        (entry.buffer, entry.hold) = (Some(lent.buffer), Hold::None);
        Ok(lent.entry)
    }

    /// The entry `started` names, while it stands at that start's generation and dispatch and owes the polling side's report `owed`, which each report names for itself. The key alone selects an entry, its generation and the number of its dispatch, and nothing else of the request there: an entry's generation rises only once the polling side owes nothing more for its request, and a dispatch number names one start, so the key of an earlier request of the entry, or of a start that went back, selects none. Two starts that are both with the polling side each have a live key, and the lookup takes a report under the other one's key as that one's. [`publish`](Self::publish) and [`unstarted`](Self::unstarted) still refuse such a report by the place of the buffer it brings, which tells the two starts apart where buffers hold a byte, and `unstarted` by the request and its instants as well; [`admitted`](Self::admitted) and [`retired`](Self::retired) bring nothing to hold it to and take it.
    fn started(&mut self, started: Started, owed: Owed) -> Option<&mut Entry> {
        let named = (started.generation, started.dispatch);
        (self.entries.get_mut(started.entry as usize))
            .filter(|entry| (entry.generation, entry.dispatch) == named && entry.owed == owed)
    }

    /// The entry `ticket` names, while it holds that ticket's request with its terminal unread.
    fn named(&mut self, ticket: Ticket) -> Option<&mut Entry> {
        #[cfg(any(test, kani))]
        let forgetful = self.plant == Some(Plant::Forgetful);
        let entry = self.entries.get_mut(ticket.entry as usize)?;
        let own = entry.generation == ticket.generation;
        #[cfg(any(test, kani))]
        let own = own || forgetful;
        (own && entry.phase != Phase::Idle).then_some(entry)
    }

    /// This table with `plant`, the planted defect of a negative control.
    #[cfg(any(test, kani))]
    pub(super) fn planted(mut self, plant: Plant) -> Self {
        self.plant = Some(plant);
        self
    }

    /// This table with the planted defect of a negative control: its takes and cancels ignore the generation a ticket names.
    #[cfg(any(test, kani))]
    pub(super) fn forgetting_generations(self) -> Self {
        self.planted(Plant::Forgetful)
    }

    /// The place of entry `at`'s buffer while it stands in the entry itself, at home or with a queued request; `None` while it is out of the entry.
    #[cfg(test)]
    pub(super) fn kept(&self, at: u32) -> Option<(usize, usize)> {
        self.entries[at as usize].buffer.as_deref().map(place_of)
    }

    /// Builds the terminal of the request entry `at` holds queued or driven: `outcome` at `now_us`, with no result. A queued request leaves the inbox with its buffer where it stands, in the entry; a driven one's buffer stays with the polling side, which still owes its answer.
    fn end(&mut self, at: u32, outcome: Outcome, now_us: u64) {
        let entry = &mut self.entries[at as usize];
        entry.timed(now_us);
        entry.terminal = Some(Terminal::without_result(
            outcome,
            entry.intended_us,
            entry.attempted_us,
            entry.admitted_us,
            now_us,
        ));
        (entry.end_us, entry.carried) = (now_us, false);
        if replace(&mut entry.phase, Phase::Ended) == Phase::Queued {
            self.inbox.unlink(&mut self.entries, at);
        }
    }

    /// Takes entry `at` out of use once nothing of its last request stands: no request or unread terminal, no [`Lent`] or [`Done`] out, nothing owed by the polling side, and the buffer home. An entry whose buffer a [`discharge`](Self::discharge) left with the polling side leaves the count there instead and is not free. An entry whose buffer is home is then free again, last among the free ones, at its next generation where a ticket named this one; one whose last generation a ticket named joins no list and takes no further request. Each caller passes an entry that is in use.
    fn settle(&mut self, at: u32) {
        let entry = &mut self.entries[at as usize];
        let settled =
            entry.phase == Phase::Idle && entry.hold == Hold::None && entry.owed == Owed::Nothing;
        if !settled {
            return;
        }
        self.in_use -= 1;
        // ONE BUFFER: an entry that holds nothing and is owed nothing has its buffer home, but where a discharge ended the debt of a terminal: that buffer went with the polling side. Such an entry has no buffer to take a request with, so it is counted no more and not free. No call settles it a second time: it stands under no hold, no ticket names it, no report is owed for it, and a later discharge passes it over.
        if entry.buffer.is_none() {
            return;
        }
        // GENERATIONS: a ticket of the entry's next request differs from every earlier one, so an entry whose last generation a ticket named takes no further request.
        if replace(&mut entry.ticketed, false) {
            let Some(next) = entry.generation.checked_add(1) else {
                return;
            };
            entry.generation = next;
        }
        self.free.push(&mut self.entries, at);
    }
}

#[cfg(kani)]
impl Table {
    /// The generation entry `at` holds: its request's while it holds one, and its next ticket's while it is free. `None` for an index past the table.
    pub(super) fn generation(&self, at: u32) -> Option<u64> {
        self.entries.get(at as usize).map(|entry| entry.generation)
    }

    /// The entry the next lend takes; `None` for a table with no free entry.
    pub(super) fn next_free(&self) -> Option<u32> {
        (self.free.head != NONE).then_some(self.free.head)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A report that brings a buffer back is held to the length its entry recorded at the start, beside the address. With the address as recorded and the recorded length one byte short of the buffer's, and again with it one byte past, where the buffer is the shorter of the two, the start does not go back and its terminal is not published; with the length as recorded again, the same terminal is published.
    #[test]
    fn a_buffer_that_comes_back_is_held_to_the_recorded_length_at_one_address() {
        let limits = Limits {
            metadata_cap: 4,
            body_cap: 12,
        };
        let mut table = Table::new(1, limits);
        let _ticket = (table.submit([7; 32], Request::Get, 1, 100, 10)).unwrap();
        let Some(Work::Start {
            started,
            mut submit,
        }) = table.next(11)
        else {
            panic!("the queued get starts");
        };
        let at = started.entry as usize;
        let recorded = table.entries[at].out;
        assert_eq!(
            recorded,
            (submit.buffer.as_ptr().addr(), 16),
            "the premise: the entry recorded the buffer's address and its length"
        );

        for other in [15, 17] {
            table.entries[at].out.1 = other;
            submit = (table.unstarted(started, submit))
                .expect_err("a start whose buffer has another length than the recorded one");
        }
        let mut terminal = Terminal::of(submit, Outcome::Complete, 12);
        for other in [15, 17] {
            table.entries[at].out.1 = other;
            terminal = (table.publish(started, terminal, 12))
                .expect_err("a terminal whose buffer has another length than the recorded one");
        }

        table.entries[at].out = recorded;
        assert_eq!(table.publish(started, terminal, 13), Ok(true));
    }

    /// A lent buffer comes home held to the length its entry recorded at the lend, beside the address. The table's own `Lent` returns; with the address as recorded and the recorded length one byte short of the buffer's at one entry, and one byte past it at the other, where the buffer is the shorter of the two, the unlend hands the loan back and the entry stays lent.
    #[test]
    fn a_lent_buffer_comes_home_held_to_the_recorded_length_at_one_address() {
        let limits = Limits {
            metadata_cap: 4,
            body_cap: 12,
        };
        let mut table = Table::new(2, limits);
        let lent = table.lend(10).unwrap();
        table.unlend(lent).unwrap();

        for other in [15, 17] {
            let lent = table.lend(11).unwrap();
            let at = lent.entry as usize;
            assert_eq!(
                table.entries[at].out,
                (lent.buffer.as_ptr().addr(), 16),
                "the premise: the entry recorded the buffer's address and its length"
            );
            table.entries[at].out.1 = other;
            let Err(back) = table.unlend(lent) else {
                panic!("a lent buffer of another length than the recorded one, {other}");
            };
            assert!(
                table.entries[at].hold == Hold::Lent && table.entries[at].buffer.is_none(),
                "the entry stays lent"
            );
            assert_eq!(back.buffer.len(), 16, "the loan comes back whole");
        }
    }

    /// A table that handed out its last dispatch number starts no further request. With one number left, a request starts under it and goes back; a turn ahead of its deadline then hands out nothing, and a turn at its deadline ends it `Expired`, which a take reads.
    #[test]
    fn a_table_that_spent_its_dispatch_numbers_starts_no_further_request() {
        let limits = Limits {
            metadata_cap: 0,
            body_cap: 0,
        };
        let mut table = Table::new(1, limits);
        table.dispatched = u64::MAX - 1;
        let ticket = (table.submit([7; 32], Request::Get, 1, 100, 10)).unwrap();
        let Some(Work::Start { started, submit }) = table.next(11) else {
            panic!("the last dispatch number starts the request");
        };
        assert_eq!(started.dispatch, u64::MAX);
        (table.unstarted(started, submit)).expect("the start goes back");

        assert!(table.next(12).is_none(), "no number is left for a start");
        assert!(table.waiting(), "the request stays queued");
        assert!(matches!(table.next(100), Some(Work::Expired { entry: 0 })));
        let Taken::Done(done) = table.take(ticket, 101) else {
            panic!("the turn wrote the request's terminal");
        };
        assert_eq!(done.terminal().outcome, Outcome::Expired);
        (table.release(done)).expect("the terminal is this table's");
        assert_eq!(
            table.counters().entries_in_use,
            0,
            "the request that did not start kept its buffer in its entry and owes nothing"
        );
    }

    /// The two counts add with saturation. With each at its largest value, one more refused lend and one more dropped result that an owner's reply decided leave both there, where a plain addition overflows.
    #[test]
    fn the_busy_count_and_the_late_count_stand_at_their_largest_value() {
        let limits = Limits {
            metadata_cap: 0,
            body_cap: 0,
        };
        let mut table = Table::new(1, limits);
        (table.busy, table.late_results) = (u64::MAX, u64::MAX);
        let ticket = (table.submit([7; 32], Request::Get, 1, 100, 10)).unwrap();
        assert_eq!(table.lend(11).unwrap_err(), Refusal::Busy);
        let Some(Work::Start { started, submit }) = table.next(12) else {
            panic!("the queued get starts");
        };
        assert!(table.cancel(ticket));
        let late = Terminal::of(submit, Outcome::Complete, 13);
        assert_eq!(table.publish(started, late, 13), Ok(false));
        let counters = table.counters();
        assert_eq!((counters.busy, counters.late_results), (u64::MAX, u64::MAX));
    }

    /// An ended request holds its terminal until a take or a cancel removes it, and no call sequence leaves one without. With the terminal of an ended entry taken out by hand, a take of its ticket panics by the invariant's name in place of answering `Gone`.
    #[test]
    #[should_panic(expected = "an ended request holds its terminal")]
    fn negative_control_a_take_of_an_ended_request_with_no_terminal_panics_by_name() {
        let limits = Limits {
            metadata_cap: 0,
            body_cap: 0,
        };
        let mut table = Table::new(1, limits);
        let ticket = (table.submit([7; 32], Request::Get, 1, 100, 10)).unwrap();
        assert!(matches!(table.next(100), Some(Work::Expired { entry: 0 })));
        table.entries[0].terminal = None;
        let _ = table.take(ticket, 101);
    }

    /// A call's time stands at or behind the attempt of the request it names, which a caller that reads one clock holds. A turn at a time before a queued request's attempt stops by that name in a build with debug assertions.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "a call's time stands before its request's attempt")]
    fn negative_control_a_turn_at_a_time_before_a_queued_request_s_attempt_panics_by_name() {
        let limits = Limits {
            metadata_cap: 0,
            body_cap: 0,
        };
        let mut table = Table::new(1, limits);
        let _ticket = (table.submit([7; 32], Request::Get, 1, 100, 10)).unwrap();
        let _ = table.next(9);
    }
}
