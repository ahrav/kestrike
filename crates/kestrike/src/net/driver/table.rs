//! The completion table of a hosted handle: a fixed set of entries, each with a generation and one heap buffer, and the inbox of the requests that wait for the polling side. The state is plain: it holds no lock and reads no clock, so the handle's lock wraps it and every call takes the time it needs.
//!
//! Invariants owned by this module:
//!
//! - BOUNDED: the entries and their buffers are allocated at construction, and the free list, the inbox and the cancel list are threaded through the entries' own links, so no call allocates. A call that finds no free entry is refused `Busy` and changes nothing but the count of such refusals.
//! - ONE BUFFER: an entry's buffer stands in exactly one place: in its entry, at home or with a queued request; with a [`Lent`]; with the polling side, from the start of its request to the terminal it publishes; in that unread terminal; or in a [`Done`] a take removed. It moves between them and no call copies a byte of it.
//! - ONE TERMINAL: a request's terminal is written once, by whichever comes first of the polling side's [`Table::publish`], a [`Table::take`] at or after the deadline, the polling side's [`Table::next`] at or after the deadline of a request it has not started, and [`Table::stop`]. It stays as written; a result the polling side publishes behind it is dropped and counted.
//! - GENERATIONS: a [`Ticket`] names an entry and the entry's generation at the submit. An entry takes another request only once its buffer is home, no [`Lent`] or [`Done`] of it is out and the polling side reported its request retired; where a ticket named its generation, the generation then rises by one, and an entry whose last generation a ticket named takes no further request. So no ticket reads the terminal of another request than its own.
//!
//! The handle's side calls [`Table::lend`], [`Table::put`], [`Table::submit`], [`Table::take`], [`Table::cancel`], [`Table::unlend`] and [`Table::release`]; the polling side calls [`Table::next`], [`Table::admitted`], [`Table::publish`] and [`Table::retired`]; a stop calls [`Table::close`] and then [`Table::stop`].
//!
//! # What the late count rests on
//!
//! [`Counters::late_results`] counts a dropped publication that reads `Failed` and none that reads `Expired` or `Cancelled`, so for a sent invalidate it tells the first ending from the other two. Which of the three the request driver publishes rests on CONFIRM UNCHALLENGED, the premise of the driver's invariants: the engine takes no CHALLENGE that echoes a CONFIRM, which rests on an owner that answers a CONFIRM with a READY alone and on a client boot nonce that no earlier client bore. Where the engine takes one, the driver can miss an activation, and an invalidate sent before it then ends `Failed` one activation late, or `Expired`, or `Cancelled`, and this count moves with that. None of the three endings says whether the invalidate applied, and neither does the count.

use std::mem::replace;

use super::operation::{Limits, Outcome, Refusal, Request, Submit, Terminal};

/// Names one request: its entry and the entry's generation at the submit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "a request's terminal, and with it its entry, is reached through its ticket alone"]
pub struct Ticket {
    pub entry: u32,
    pub generation: u64,
}

/// One entry's buffer, lent for writing ahead of a put, with the time of the call that lent it. It holds its entry until [`Table::put`] or [`Table::unlend`] takes it.
#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
#[must_use = "a lent buffer holds its entry until a put or an unlend takes it"]
pub struct Lent {
    entry: u32,
    attempted_us: u64,
    buffer: Box<[u8]>,
}

impl Lent {
    /// The buffer, metadata then body.
    pub fn buffer(&mut self) -> &mut [u8] {
        &mut self.buffer
    }

    /// The time of the call that lent the buffer.
    pub fn attempted_us(&self) -> u64 {
        self.attempted_us
    }
}

/// A request's terminal as a take removed it from the table, with the clock read behind the deciding turn. It holds its entry until [`Table::release`] takes it.
#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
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

    /// The clock read behind the deciding turn; the terminal's own `decided_us` where a take or the stop wrote it.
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

/// One piece of work the table hands the polling side.
#[derive(Debug)]
pub enum Work {
    /// A queued request, which the polling side starts and answers with [`Table::publish`] and then [`Table::retired`].
    Start { entry: u32, submit: Submit },
    /// The caller cancelled the request the polling side holds for `entry`.
    Cancel { entry: u32 },
    /// A queued request reached its deadline unstarted: its terminal reads `Expired`, and its waiters are to be woken.
    Expired { entry: u32 },
}

/// One owned snapshot of the table's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    /// Entries that are not free: lent, or holding a request, its terminal, or what a request left to return.
    pub entries_in_use: u32,
    /// Calls refused `Busy`.
    pub busy: u64,
    /// Results the polling side published behind a terminal or a cancel, which were dropped. One that reads `Expired`, `Cancelled`, `NotStarted` or `OwnerUnavailable` is not counted: it is the same ending, or an ending the driver wrote with no send call that reported a frame of the request taken. For a sent invalidate the count tells a `Failed` publication from an `Expired` or a `Cancelled` one under the premise the module states, and says of none whether the invalidate applied.
    pub late_results: u64,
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
    /// Its terminal is written and unread.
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

/// One entry. Its fields are plain values beside the buffer and the terminal, so a call writes the fields it changes and moves no request as a whole.
#[cfg_attr(test, derive(Clone))]
struct Entry {
    generation: u64,
    /// Whether a ticket was issued at this generation; the entry's next request then takes the next one.
    ticketed: bool,
    /// The buffer while it stands in the entry: at home, and with a queued request until the polling side starts it.
    buffer: Option<Box<[u8]>>,
    /// A [`Lent`] or a [`Done`] of this entry is out.
    held: bool,
    owed: Owed,
    phase: Phase,
    /// Whether the entry stands in the cancel list.
    cancelled: bool,
    /// The entries before and after this one in the list it stands in.
    before: u32,
    after: u32,
    /// The request and its instants, from its queueing on.
    key: [u8; 32],
    request: Request,
    intended_us: u64,
    attempted_us: u64,
    deadline_us: u64,
    /// The time of the turn that admitted the request, once the polling side published it.
    admitted_us: Option<u64>,
    /// The unread terminal, the clock read behind its deciding turn, and whether it holds the entry's buffer.
    terminal: Option<Terminal>,
    end_us: u64,
    carried: bool,
}

/// No entry: the end of a list.
const NONE: u32 = u32::MAX;

/// A list of entries in order, threaded through their own links. An entry stands in at most one of the table's lists at a time: free, queued, or cancelled with the polling side untold.
#[derive(Clone, Copy)]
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
#[cfg_attr(test, derive(Clone))]
pub struct Table {
    limits: Limits,
    entries: Box<[Entry]>,
    /// The free entries; a call takes the first.
    free: List,
    /// The queued entries, in submit order.
    inbox: List,
    /// The entries whose driven request the caller cancelled, until the polling side takes the notice.
    cancels: List,
    closed: bool,
    in_use: u32,
    busy: u64,
    late_results: u64,
    /// A negative control's planted defect: a ticket reaches its entry's request whatever generation it names.
    #[cfg(any(test, kani))]
    forgetful: bool,
}

impl Entry {
    /// A free entry at `generation` with a buffer of `room` bytes at home.
    fn free(room: usize, generation: u64) -> Self {
        Self {
            generation,
            ticketed: false,
            buffer: Some(vec![0; room].into_boxed_slice()),
            held: false,
            owed: Owed::Nothing,
            phase: Phase::Idle,
            cancelled: false,
            before: NONE,
            after: NONE,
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

impl Table {
    /// A table of `entries` free entries at generation 0, each with a buffer of both caps of `limits`.
    pub fn new(entries: u32, limits: Limits) -> Self {
        Self::starting_at(entries, limits, 0)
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
            closed: false,
            in_use: 0,
            busy: 0,
            late_results: 0,
            #[cfg(any(test, kani))]
            forgetful: false,
        };
        for at in 0..entries {
            table.free.push(&mut table.entries, at);
        }
        table
    }

    /// The entries the table holds, free or not.
    pub fn entries(&self) -> u32 {
        self.entries.len() as u32
    }

    /// Reserves a free entry and lends its buffer at `now_us`, the time of the caller's call.
    ///
    /// # Errors
    ///
    /// `Stopped` once admission is closed, then `Busy` for a table with no free entry, which the counters count. A refusal changes nothing else.
    pub fn lend(&mut self, now_us: u64) -> Result<Lent, Refusal> {
        if self.closed {
            return Err(Refusal::Stopped);
        }
        let Some(at) = self.free.pop(&mut self.entries) else {
            self.busy += 1;
            return Err(Refusal::Busy);
        };
        self.in_use += 1;
        let entry = &mut self.entries[at as usize];
        entry.held = true;
        // ONE BUFFER: a free entry's buffer is home.
        let buffer = entry.buffer.take().expect("a free entry holds its buffer");
        Ok(Lent {
            entry: at,
            attempted_us: now_us,
            buffer,
        })
    }

    /// Returns a lent buffer unused; its entry is free again.
    pub fn unlend(&mut self, lent: Lent) {
        let entry = &mut self.entries[lent.entry as usize];
        (entry.buffer, entry.held) = (Some(lent.buffer), false);
        self.settle(lent.entry);
    }

    /// Queues `request` for `key` with the lent buffer at `now_us`, the time of the caller's call; the request's `attempted_us` is the time of the call that lent the buffer.
    ///
    /// # Errors
    ///
    /// `Stopped` once admission is closed, then `Invalid` as [`Limits::admits`] judges the request at `now_us`. A refusal returns the buffer to its entry, which is free again at the generation it had: no ticket names it.
    pub fn put(
        &mut self,
        lent: Lent,
        key: [u8; 32],
        request: Request,
        intended_us: u64,
        deadline_us: u64,
        now_us: u64,
    ) -> Result<Ticket, Refusal> {
        let (at, attempted_us) = (lent.entry, lent.attempted_us);
        let submit = Submit {
            key,
            request,
            intended_us,
            attempted_us,
            deadline_us,
            buffer: lent.buffer,
        };
        let refused = if self.closed {
            Some(Refusal::Stopped)
        } else if !self.limits.admits(&submit, now_us) {
            Some(Refusal::Invalid)
        } else {
            None
        };
        let entry = &mut self.entries[at as usize];
        (entry.buffer, entry.held) = (Some(submit.buffer), false);
        if let Some(cause) = refused {
            self.settle(at);
            return Err(cause);
        }
        (entry.key, entry.request) = (key, request);
        (entry.intended_us, entry.attempted_us) = (intended_us, attempted_us);
        (entry.deadline_us, entry.admitted_us) = (deadline_us, None);
        entry.phase = Phase::Queued;
        entry.ticketed = true;
        let generation = entry.generation;
        self.inbox.push(&mut self.entries, at);
        Ok(Ticket {
            entry: at,
            generation,
        })
    }

    /// Queues a get or an invalidate of `key` with a free entry's own buffer at `now_us`, the time of the caller's call: a [`lend`](Self::lend) and a [`put`](Self::put) in one call. A put's bytes are the caller's to write, so a put goes through a lent buffer.
    ///
    /// # Errors
    ///
    /// `Invalid` for a put; then as [`lend`](Self::lend) refuses, then as [`put`](Self::put) does, so a full table answers `Busy` ahead of `Invalid`. A refusal changes no request and no generation; a `Busy` one is counted.
    pub fn submit(
        &mut self,
        key: [u8; 32],
        request: Request,
        intended_us: u64,
        deadline_us: u64,
        now_us: u64,
    ) -> Result<Ticket, Refusal> {
        if matches!(request, Request::Put { .. }) {
            return Err(Refusal::Invalid);
        }
        let lent = self.lend(now_us)?;
        self.put(lent, key, request, intended_us, deadline_us, now_us)
    }

    /// Reads and removes the terminal of `ticket`'s request at `now_us`. A request with no terminal at or after its deadline gets `Expired` here, stamped `now_us`, and that terminal is returned: a queued one never starts, and a driven one's later result is dropped.
    pub fn take(&mut self, ticket: Ticket, now_us: u64) -> Taken {
        let Some(entry) = self.named(ticket) else {
            return Taken::Gone;
        };
        let (at, deadline_us) = (ticket.entry, entry.deadline_us);
        if entry.phase != Phase::Ended {
            if now_us < deadline_us {
                return Taken::Pending { deadline_us };
            }
            self.end(at, Outcome::Expired, now_us);
        }
        let entry = &mut self.entries[at as usize];
        // ONE TERMINAL: an ended request holds its terminal until this take or a cancel removes it.
        let Some(terminal) = entry.terminal.take() else {
            return Taken::Gone;
        };
        (entry.phase, entry.held) = (Phase::Idle, true);
        Taken::Done(Done {
            entry: at,
            carried: entry.carried,
            terminal,
            end_us: entry.end_us,
        })
    }

    /// Returns a taken terminal; its entry is free again once the polling side reported its request retired.
    pub fn release(&mut self, done: Done) {
        let entry = &mut self.entries[done.entry as usize];
        if done.carried {
            entry.buffer = Some(done.terminal.into_buffer());
        }
        entry.held = false;
        self.settle(done.entry);
    }

    /// Cancels `ticket`'s request and returns whether this call did: true for a request whose terminal no take removed and no earlier call cancelled. A queued request never starts; a driven one ends with the polling side, unread, once [`next`](Self::next) handed its cancel on; an unread terminal is discarded.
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
            Phase::Idle => {}
        }
        self.settle(at);
        true
    }

    /// Whether the polling side has something to take: a cancel, a queued request, or the close of admission.
    pub fn waiting(&self) -> bool {
        self.closed || !self.cancels.is_empty() || !self.inbox.is_empty()
    }

    /// The next piece of work for the polling side's turn at `now_us`: each cancel, then each queued request in submit order. A request queued at or after its deadline never starts and gets `Expired`, stamped `now_us`. Once admission is closed it hands out cancels alone: a queued request starts no more and ends at its deadline or at the stop.
    pub fn next(&mut self, now_us: u64) -> Option<Work> {
        if let Some(at) = self.cancels.pop(&mut self.entries) {
            self.entries[at as usize].cancelled = false;
            return Some(Work::Cancel { entry: at });
        }
        let at = self.inbox.head;
        // Behind the close the stop ends what is queued, with each buffer in its entry.
        if at == NONE || self.closed {
            return None;
        }
        let entry = &mut self.entries[at as usize];
        if now_us >= entry.deadline_us {
            self.end(at, Outcome::Expired, now_us);
            return Some(Work::Expired { entry: at });
        }
        // ONE BUFFER: a queued request's buffer stands in its entry.
        let buffer = (entry.buffer.take()).expect("a queued entry holds its buffer");
        (entry.owed, entry.phase) = (Owed::Terminal, Phase::Driven);
        let submit = Submit {
            key: entry.key,
            request: entry.request,
            intended_us: entry.intended_us,
            attempted_us: entry.attempted_us,
            deadline_us: entry.deadline_us,
            buffer,
        };
        self.inbox.unlink(&mut self.entries, at);
        Some(Work::Start { entry: at, submit })
    }

    /// Records `admitted_us`, the time of the turn whose engine call admitted the request the polling side holds for entry `at`, so a terminal written here ahead of the polling side's own carries it.
    pub fn admitted(&mut self, at: u32, admitted_us: u64) {
        if let Some(entry) = self.entries.get_mut(at as usize)
            && entry.phase == Phase::Driven
        {
            entry.admitted_us = Some(admitted_us);
        }
    }

    /// Publishes `terminal`, the polling side's one answer to the request it started for entry `at`, with `end_us`, the clock read behind the deciding turn, and returns whether the entry's waiters have a terminal to read. Behind a terminal written here first, or a cancel, the result is dropped and counted, and its buffer goes home.
    pub fn publish(&mut self, at: u32, terminal: Terminal, end_us: u64) -> bool {
        let Some(entry) = self.entries.get_mut(at as usize) else {
            return false;
        };
        if entry.owed != Owed::Terminal {
            return false;
        }
        entry.owed = Owed::Retirement;
        if entry.phase == Phase::Driven {
            (entry.phase, entry.end_us, entry.carried) = (Phase::Ended, end_us, true);
            entry.terminal = Some(terminal);
            return true;
        }
        // The result is dropped. It counts as late unless it carries no result of the owner: the same deadline or cancel, or an ending the driver wrote with no send call that reported a frame of the request taken.
        let resultless = matches!(
            terminal.outcome,
            Outcome::Expired | Outcome::Cancelled | Outcome::NotStarted | Outcome::OwnerUnavailable
        );
        self.late_results += u64::from(!resultless);
        entry.buffer = Some(terminal.into_buffer());
        false
    }

    /// Records that the engine's request behind entry `at`'s published terminal retired; the entry is free again once its terminal was taken and returned, or discarded.
    pub fn retired(&mut self, at: u32) {
        let Some(entry) = self.entries.get_mut(at as usize) else {
            return;
        };
        if entry.owed == Owed::Retirement {
            entry.owed = Owed::Nothing;
            // A cancel the polling side never took names a request that is gone; the entry's next request is another.
            if replace(&mut entry.cancelled, false) {
                self.cancels.unlink(&mut self.entries, at);
            }
            self.settle(at);
        }
    }

    /// Closes admission: every later lend, put and submit is refused `Stopped`. A request the polling side holds goes on; a queued one starts no more and ends at its deadline or at the stop.
    pub fn close(&mut self) {
        self.closed = true;
    }

    /// Whether admission is closed.
    pub fn closed(&self) -> bool {
        self.closed
    }

    /// Closes admission and ends every request that has no terminal `Stopped`, stamped `now_us`: the stop's outcome. Written terminals stay readable, a [`Lent`] and a [`Done`] stay valid, and the polling side is handed no further work.
    pub fn stop(&mut self, now_us: u64) {
        self.closed = true;
        while let Some(at) = self.cancels.pop(&mut self.entries) {
            self.entries[at as usize].cancelled = false;
        }
        for at in 0..self.entries() {
            if matches!(
                self.entries[at as usize].phase,
                Phase::Queued | Phase::Driven
            ) {
                self.end(at, Outcome::Stopped, now_us);
            }
        }
    }

    /// An owned snapshot of the counters.
    pub fn counters(&self) -> Counters {
        Counters {
            entries_in_use: self.in_use,
            busy: self.busy,
            late_results: self.late_results,
        }
    }

    /// The entry `ticket` names, while it holds that ticket's request with its terminal unread.
    fn named(&mut self, ticket: Ticket) -> Option<&mut Entry> {
        #[cfg(any(test, kani))]
        let forgetful = self.forgetful;
        let entry = self.entries.get_mut(ticket.entry as usize)?;
        let own = entry.generation == ticket.generation;
        #[cfg(any(test, kani))]
        let own = own || forgetful;
        (own && entry.phase != Phase::Idle).then_some(entry)
    }

    /// This table with the planted defect of a negative control: its takes and cancels ignore the generation a ticket names.
    #[cfg(any(test, kani))]
    pub(super) fn forgetting_generations(mut self) -> Self {
        self.forgetful = true;
        self
    }

    /// Writes `outcome` at `now_us` as the terminal of the request entry `at` holds queued or driven, with no result. A queued request leaves the inbox with its buffer where it stands, in the entry; a driven one's buffer stays with the polling side, which still owes its answer.
    fn end(&mut self, at: u32, outcome: Outcome, now_us: u64) {
        let entry = &mut self.entries[at as usize];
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

    /// Frees entry `at` once nothing of its last request stands: no request or unread terminal, no [`Lent`] or [`Done`] out, nothing owed by the polling side, and the buffer home. Each caller passes an entry that is in use.
    fn settle(&mut self, at: u32) {
        let entry = &mut self.entries[at as usize];
        let settled = entry.phase == Phase::Idle
            && !entry.held
            && entry.owed == Owed::Nothing
            && entry.buffer.is_some();
        if !settled {
            return;
        }
        self.in_use -= 1;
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
