//! The Kani harness checks each ticket returned by [`Table`](super::table::Table) against the caller-held model's lent entry and generation.
//!
//! The harness samples `DEADLINE_US - 1` and `DEADLINE_US` to check behavior immediately before and at the request deadline. Each request of it is a get with a buffer of no byte under caps of zero, so its deadline alone decides whether it is valid: the model expects a ticket at the earlier time and the refusal `Invalid` at the later one from those two constants, and calls no predicate of `Limits`.
//!
//! `any_call_on_a_fresh_table_keeps_the_bound_and_each_ticket_to_its_own_request` runs one symbolic call on a two-entry table, then takes each request a ticket still names. The call is one of ten, and on a fresh table nine of them reach the table: `lend`, `submit`, `next`, `close`, `stop`, `take`, `cancel`, `admitted` and `retired`. The polling side holds no request there, so `publish` has no path in it.
//!
//! Each proof covers one symbolic call from its own starting state.
//!
//! `a_polling_call_for_a_driven_request_keeps_the_bound_and_its_ticket_to_its_own_request` starts from a request the polling side holds and runs one symbolic call of `next`, `admitted`, `retired` or `publish`; `publish` reaches the table for the driven entry alone. The model counts the starts and holds each start to the next number of that count, from 1. A report carries its entry's generation and any dispatch number, and the model expects it to apply under the number of the entry's last start alone: a publication under another number comes back whole and then goes under its start's own. `a_stale_ticket_of_a_reused_entry_reads_gone` runs the table's own calls to a reused entry and holds each step: the lend, the first submit and the cancellation succeed at every initial generation, and at the last one, and there alone, the second submit is refused `Busy`. `a_planted_take_that_ignores_the_generation_reads_another_request_s_terminal` runs the same calls on [`Table::forgetting_generations`], where its cover shows the stale ticket's take returning the second request's terminal. `a_planted_take_behind_a_driven_request_s_retirement_reads_the_next_request_s_terminal` runs the planted table of one entry through the polling side's calls to the same cover.
//!
//! Bounds: two entries, any initial generation, buffers of no byte, gets alone. Two symbolic calls in sequence and a symbolic call behind any other prefix exceed 12 GiB in the solver; `net::driver::table_sequences_tests` walks every sequence of six calls over a closed argument set. Neither piece holds two or more symbolic calls in sequence, or a symbolic call from a state other than the fresh and the driven one. The harness calls none of `Table::unlend`, `Table::release`, `Table::unstarted` and `Table::contain`, and calls `Table::closed_by` and `Table::put` only as the table's own calls run them, `closed_by` inside its lend and its put and `put` inside its submit, on the loan that submit made: no caller holds a lent buffer or a taken terminal ahead of a proof's one call, and no start of a proof goes back. No path of the two one-call proofs has a `Busy` refusal or a late result either. The walk alone holds those six: an unlend, a put through a caller's loan, a release, a start that goes back, a `Busy` refusal and a late result; of them the proof of the reused entry reaches one, the `Busy` refusal of its second submit at the last generation, and reads no count behind it. Beside those, no path of the two one-call proofs reaches a cancel of a live request, a turn's notice of a cancel, a turn that finds a queued request at its deadline, a retirement that applies or a stop that ends a request, so the model's writes behind those five are checked by neither proof; the walk holds them as well. A proof starts one request at most, so the model's count holds the first start's number alone: that a later start bears a higher one is the walk's. `Table::contain` is called by neither the two proofs nor the walk, and neither calls `Table::closed_by` directly: the cases of `net::driver::table_tests` hold what a containment ends and refuses and read `closed_by` itself, and the walk holds the cause a closed table refuses with. The harness calls none of the rekey's four methods either, `Table::ask_rekey`, `Table::rekey_answer`, `Table::decide_rekey` and `Table::rekey_awaited`, so no proof asks a rekey: `net::driver::table_rekey_tests` walks every sequence of six calls with a rekey among them and holds the rekey's place among the queued requests.

#[cfg(kani)]
mod verification {
    use super::super::operation::{Limits, Outcome, Refusal, Request, Submit, Terminal};
    use super::super::table::{Counters, Done, Lent, Started, Table, Taken, Ticket, Work};

    const ENTRIES: usize = 2;

    const LIMITS: Limits = Limits {
        metadata_cap: 0,
        body_cap: 0,
    };

    const KEY: [u8; 32] = [0; 32];

    const DEADLINE_US: u64 = 10;

    const EARLY_US: u64 = DEADLINE_US - 1;

    const STALE_MARKER: u64 = 10;

    #[derive(Clone, Copy)]
    enum Stage {
        Queued,
        Driven,
        Ended { outcome: Outcome, end_us: u64 },
    }

    impl Stage {
        fn queued(self) -> bool {
            matches!(self, Self::Queued)
        }

        fn driven(self) -> bool {
            matches!(self, Self::Driven)
        }
    }

    #[derive(Clone, Copy)]
    struct Live {
        generation: u64,
        marker: u64,
        deadline_us: u64,
        stage: Stage,
    }

    struct Holders {
        generation: u64,
        ticketed: bool,
        retired: bool,
        issued: Option<u64>,
        /// The number of the entry's last start by the model's count of the starts; zero while no turn started a request of the entry.
        dispatch: u64,
        lent: Option<Lent>,
        live: Option<Live>,
        done: Option<Done>,
        started: Option<Submit>,
        unretired: bool,
        notice: bool,
    }

    impl Holders {
        fn new(generation: u64) -> Self {
            Self {
                generation,
                ticketed: false,
                retired: false,
                issued: None,
                dispatch: 0,
                lent: None,
                live: None,
                done: None,
                started: None,
                unretired: false,
                notice: false,
            }
        }

        fn in_use(&self) -> bool {
            self.lent.is_some()
                || self.live.is_some()
                || self.done.is_some()
                || self.started.is_some()
                || self.unretired
        }

        fn free(&self) -> bool {
            !self.in_use() && !self.retired
        }

        fn queued(&self) -> bool {
            self.live.is_some_and(|live| live.stage.queued())
        }

        fn settle(&mut self) {
            if self.in_use() || !std::mem::replace(&mut self.ticketed, false) {
                return;
            }
            match self.generation.checked_add(1) {
                Some(next) => self.generation = next,
                None => self.retired = true,
            }
        }
    }

    struct Model {
        table: Table,
        entries: [Holders; ENTRIES],
        closed: bool,
        /// The starts the table handed out, by the model's own count: each start bears the next number, from 1.
        dispatched: u64,
        busy: u64,
        late_results: u64,
        read_published: bool,
    }

    fn held<T>(handle: Option<T>) -> T {
        match handle {
            Some(handle) => handle,
            None => {
                kani::assume(false);
                unreachable!("the history ends where a call names a handle no caller holds")
            }
        }
    }

    /// Whether a request of the harness is valid at `now_us`. Each is a get whose buffer of no byte holds both caps of [`LIMITS`], which are zero, so its deadline alone decides: a deadline not after the call's time is refused.
    fn valid(now_us: u64) -> bool {
        DEADLINE_US > now_us
    }

    impl Model {
        fn new() -> Self {
            let generation: u64 = kani::any();
            Self {
                table: Table::starting_at(ENTRIES as u32, LIMITS, generation),
                entries: std::array::from_fn(|_| Holders::new(generation)),
                closed: false,
                dispatched: 0,
                busy: 0,
                late_results: 0,
                read_published: false,
            }
        }

        fn refused<T>(&mut self, result: Result<T, Refusal>) {
            let expected = if self.closed {
                Refusal::Stopped
            } else {
                Refusal::Busy
            };
            assert!(
                result.err() == Some(expected),
                "a closed table refuses Stopped, and an open one with no free entry Busy"
            );
            if expected == Refusal::Busy {
                self.busy += 1;
            }
        }

        fn issued(&mut self, at: usize, result: Result<Ticket, Refusal>, valid: bool, marker: u64) {
            let entry = &mut self.entries[at];
            match result {
                Ok(ticket) => {
                    assert!(valid, "the table queues a request its limits refuse");
                    assert!(
                        ticket.entry as usize == at && ticket.generation == entry.generation,
                        "a ticket names the lent entry at the entry's generation"
                    );
                    assert!(
                        entry.issued.is_none_or(|last| last < ticket.generation),
                        "two tickets of one entry carry the same generation"
                    );
                    entry.issued = Some(ticket.generation);
                    entry.ticketed = true;
                    entry.live = Some(Live {
                        generation: ticket.generation,
                        marker,
                        deadline_us: DEADLINE_US,
                        stage: Stage::Queued,
                    });
                }
                Err(refusal) => {
                    assert!(
                        refusal == Refusal::Invalid && !valid,
                        "an open table refuses a lent entry's request for another cause than its limits"
                    );
                    entry.settle();
                }
            }
        }

        fn lend(&mut self, now_us: u64) {
            let next = self.table.next_free();
            let result = self.table.lend(now_us);
            match (next, result) {
                (Some(at), Ok(lent)) if !self.closed => {
                    assert!(
                        lent.attempted_us() == now_us,
                        "a lent buffer carries the time of its lend"
                    );
                    self.entries[at as usize].lent = Some(lent);
                }
                (Some(_), Err(_)) if !self.closed => {
                    panic!("an open table with a free entry refuses a lend")
                }
                (_, result) => self.refused(result),
            }
        }

        fn submit(&mut self, marker: u64, now_us: u64) {
            let next = self.table.next_free();
            let result = self
                .table
                .submit(KEY, Request::Get, marker, DEADLINE_US, now_us);
            match next {
                Some(at) if !self.closed => self.issued(at as usize, result, valid(now_us), marker),
                _ => self.refused(result),
            }
        }

        fn named(&self, ticket: Ticket) -> Option<(usize, Live)> {
            let at = ticket.entry as usize;
            let live = self.entries.get(at)?.live?;
            (live.generation == ticket.generation).then_some((at, live))
        }

        fn take(&mut self, ticket: Ticket, now_us: u64) {
            let named = self.named(ticket);
            let taken = self.table.take(ticket, now_us);
            let Some((at, live)) = named else {
                assert!(
                    matches!(taken, Taken::Gone),
                    "a ticket that names no live request reads something"
                );
                return;
            };
            let (outcome, end_us) = match live.stage {
                Stage::Ended { outcome, end_us } => (outcome, end_us),
                Stage::Queued | Stage::Driven if now_us < live.deadline_us => {
                    assert!(
                        matches!(taken, Taken::Pending { deadline_us } if deadline_us == live.deadline_us),
                        "a request with no terminal is pending until its own deadline"
                    );
                    return;
                }
                Stage::Queued | Stage::Driven => (Outcome::Expired, now_us),
            };
            let Taken::Done(done) = taken else {
                panic!(
                    "a take returns no terminal for a request that has one or is at its deadline"
                )
            };
            assert!(
                done.terminal().intended_us == live.marker,
                "a take returns the terminal of another request than the ticket's"
            );
            assert!(
                done.terminal().outcome == outcome && done.end_us() == end_us,
                "a take returns another terminal than the one written first"
            );
            self.read_published |= outcome == Outcome::Complete;
            self.entries[at].live = None;
            self.entries[at].done = Some(done);
        }

        fn cancel(&mut self, ticket: Ticket) {
            let named = self.named(ticket);
            let cancelled = self.table.cancel(ticket);
            assert!(
                cancelled == named.is_some(),
                "a cancel answers true for another ticket than a live request's"
            );
            if let Some((at, live)) = named {
                let entry = &mut self.entries[at];
                entry.notice |= matches!(live.stage, Stage::Driven);
                entry.live = None;
                entry.settle();
            }
        }

        fn next(&mut self, now_us: u64) {
            let noticed = self.entries.iter().any(|entry| entry.notice);
            let work = self.table.next(now_us);
            let Some(work) = work else {
                assert!(
                    !noticed && (self.closed || !self.entries.iter().any(Holders::queued)),
                    "an open table keeps a cancel notice or a queued request from the polling side"
                );
                return;
            };
            if let Work::Cancel { started } = work {
                let entry = &mut self.entries[started.entry as usize];
                assert!(
                    entry.notice,
                    "a cancel notice names an entry whose driven request no caller cancelled"
                );
                entry.notice = false;
                return;
            }
            assert!(
                !noticed && !self.closed,
                "a queued request is handed on ahead of a cancel or behind the close"
            );
            let (at, started) = match work {
                Work::Start { started, submit } => {
                    (started.entry as usize, Some((started, submit)))
                }
                Work::Expired { entry } => (entry as usize, None),
                Work::Cancel { started } => (started.entry as usize, None),
                Work::Rekey(_) => panic!("no caller asked for a rekey"),
            };
            let entry = &mut self.entries[at];
            let Some(live) = entry.live.as_mut().filter(|live| live.stage.queued()) else {
                panic!("the polling side is handed an entry that holds no queued request")
            };
            assert!(
                started.is_some() == (now_us < live.deadline_us),
                "a queued request starts at or after its deadline, or expires before it"
            );
            live.stage = match &started {
                Some((started, submit)) => {
                    assert!(
                        started.generation == live.generation,
                        "a start's key names another generation than its request's ticket"
                    );
                    assert!(
                        submit.intended_us == live.marker && submit.deadline_us == live.deadline_us,
                        "the polling side starts another request than the ticket's"
                    );
                    Stage::Driven
                }
                None => Stage::Ended {
                    outcome: Outcome::Expired,
                    end_us: now_us,
                },
            };
            if let Some((started, _)) = &started {
                self.dispatched += 1;
                assert!(
                    started.dispatch == self.dispatched,
                    "a start bears another number than the next one of the table's starts"
                );
                entry.dispatch = self.dispatched;
            }
            entry.started = started.map(|(_, submit)| submit);
        }

        /// The key a polling call for entry `at` carries: the entry's present generation, which is its request's while the polling side owes anything for it, and any dispatch number, the one of the entry's last start among them.
        fn key(&self, at: u32) -> Started {
            let held = self.entries.get(at as usize);
            Started {
                entry: at,
                generation: held.map_or(0, |entry| entry.generation),
                dispatch: kani::any(),
            }
        }

        fn publish(&mut self, at: u32, now_us: u64) {
            let key = self.key(at);
            let started = self.entries.get_mut(at as usize);
            let entry = held(started);
            let submit = held(entry.started.take());
            let outcome = match kani::any::<u8>() {
                0 => Outcome::Complete,
                1 => Outcome::Failed,
                2 => Outcome::Expired,
                3 => Outcome::Cancelled,
                4 => Outcome::NotStarted,
                _ => Outcome::OwnerUnavailable,
            };
            let end_us = now_us + 1;
            let terminal = Terminal::of(submit, outcome, now_us);
            let own = Started {
                dispatch: entry.dispatch,
                ..key
            };
            // A publication under another number than its start's comes back whole, with nothing changed, and then goes under the start's own.
            let readable = match self.table.publish(key, terminal, end_us) {
                Err(terminal) => {
                    assert!(
                        key != own,
                        "the table refuses a publication under its start's own key"
                    );
                    self.table.publish(own, terminal, end_us)
                }
                taken => {
                    assert!(
                        key == own,
                        "the table takes a publication under another number than its start's"
                    );
                    taken
                }
            };
            entry.unretired = true;
            let driven = entry.live.as_mut().filter(|live| live.stage.driven());
            assert!(
                readable == Ok(driven.is_some()),
                "a publish is readable behind a terminal or a cancel, or dropped ahead of both"
            );
            match driven {
                Some(live) => live.stage = Stage::Ended { outcome, end_us },
                None => {
                    // Each request here is a get and no terminal names a deciding endpoint, so a dropped `Failed` is no late result: of the outcomes this call publishes, `Complete` alone counts.
                    let counted = outcome == Outcome::Complete;
                    self.late_results += u64::from(counted);
                }
            }
        }

        /// An admission under a key of entry `at`. The table takes it exactly while the entry owes its terminal, which is while the polling side holds a start of it whose terminal it has not published, and under that start's number alone.
        fn admitted(&mut self, at: u32, now_us: u64) {
            let key = self.key(at);
            let applied = self.table.admitted(key, now_us);
            let owing = (self.entries.get(at as usize))
                .is_some_and(|entry| entry.started.is_some() && entry.dispatch == key.dispatch);
            assert!(
                applied == owing,
                "an admission applies exactly under the number of a start the polling side holds unpublished"
            );
        }

        fn retired(&mut self, at: u32) {
            let key = self.key(at);
            let applied = self.table.retired(key);
            let owing = (self.entries.get_mut(at as usize))
                .filter(|entry| entry.unretired && entry.dispatch == key.dispatch);
            assert!(
                applied == owing.is_some(),
                "a retirement applies exactly under the number of a published start that is unretired"
            );
            if let Some(entry) = owing {
                entry.unretired = false;
                entry.notice = false;
                entry.settle();
            }
        }

        fn stop(&mut self, now_us: u64) {
            self.table.stop(now_us);
            self.closed = true;
            for entry in &mut self.entries {
                entry.notice = false;
                if let Some(live) = &mut entry.live
                    && (live.stage.queued() || live.stage.driven())
                {
                    live.stage = Stage::Ended {
                        outcome: Outcome::Stopped,
                        end_us: now_us,
                    };
                }
            }
        }

        fn agree(&self) {
            let mut in_use = 0;
            let mut free = false;
            for (at, entry) in self.entries.iter().enumerate() {
                in_use += u32::from(entry.in_use());
                free |= entry.free();
                assert!(
                    self.table.generation(at as u32) == Some(entry.generation),
                    "an entry's generation differs from its initial one plus its frees"
                );
            }
            let counters = Counters {
                entries_in_use: in_use,
                busy: self.busy,
                late_results: self.late_results,
                key_epoch: 0,
                rekeys_decided: 0,
            };
            assert!(
                self.table.counters() == counters,
                "the counters differ from the entries held, the Busy refusals and the late results"
            );
            let next = self.table.next_free();
            assert!(
                next.is_some() == free,
                "the table has a free entry exactly when the model has one"
            );
            assert!(
                next.is_none_or(|at| self.entries[at as usize].free()),
                "the next lend takes an entry a caller holds or a retired one"
            );
        }

        fn call(&mut self, kind: u8, marker: u64) {
            let now_us = if kani::any() {
                DEADLINE_US
            } else {
                DEADLINE_US - 1
            };
            match kind {
                0 => self.lend(now_us),
                1 => self.submit(marker, now_us),
                2 => self.next(now_us),
                3 => {
                    self.table.close();
                    self.closed = true;
                }
                4 => self.stop(now_us),
                kind => match kani::any::<u8>() {
                    0 => self.call_at(kind, 0, now_us),
                    1 => self.call_at(kind, 1, now_us),
                    2 => self.call_at(kind, ENTRIES as u32, now_us),
                    _ => self.call_at(kind, u32::MAX, now_us),
                },
            }
        }

        fn call_at(&mut self, kind: u8, at: u32, now_us: u64) {
            let ticket = Ticket {
                entry: at,
                generation: kani::any(),
            };
            match kind {
                5 => self.take(ticket, now_us),
                6 => self.cancel(ticket),
                7 => self.admitted(at, now_us),
                8 => self.retired(at),
                _ => self.publish(at, now_us),
            }
        }

        fn any_call(&mut self) {
            self.call(kani::any(), 0);
            self.close_out();
        }

        fn polling_call(&mut self) {
            match kani::any::<u8>() {
                0 => self.call(2, 0),
                1 => self.call(7, 0),
                2 => self.call(8, 0),
                _ => self.call(9, 0),
            }
            self.close_out();
        }

        fn close_out(&mut self) {
            self.agree();
            for at in 0..ENTRIES {
                if self.entries[at].started.is_some() {
                    self.publish(at as u32, DEADLINE_US);
                }
            }
            self.agree();
            for at in 0..ENTRIES {
                if let Some(live) = self.entries[at].live {
                    let ticket = Ticket {
                        entry: at as u32,
                        generation: live.generation,
                    };
                    self.take(ticket, kani::any());
                }
            }
        }

        fn driven() -> Self {
            let mut model = Self::new();
            model.agree();
            model.submit(STALE_MARKER, EARLY_US);
            model.agree();
            model.next(EARLY_US);
            model.agree();
            model
        }
    }

    #[kani::proof]
    #[kani::unwind(3)]
    fn any_call_on_a_fresh_table_keeps_the_bound_and_each_ticket_to_its_own_request() {
        let mut model = Model::new();
        model.agree();
        model.any_call();
        kani::cover!(
            model.entries.iter().any(|entry| entry.done.is_some()),
            "a closing take returns the terminal of its ticket's own request"
        );
    }

    #[kani::proof]
    #[kani::unwind(3)]
    fn a_polling_call_for_a_driven_request_keeps_the_bound_and_its_ticket_to_its_own_request() {
        let mut model = Model::driven();
        model.polling_call();
        kani::cover!(
            model.read_published,
            "a take reads a terminal the polling side published"
        );
    }

    /// The reused entry by the table's own calls: one entry lent, a first request cancelled while it is queued in the other, and a second request, which takes the first one's entry; then a take of the first ticket at the deadline. `None` where the table refuses a call on the way, as it does once the first ticket named the last generation.
    fn stale_take(mut table: Table) -> Option<(Ticket, Ticket, Taken)> {
        let _other = table.lend(EARLY_US).ok()?;
        let stale = (table.submit(KEY, Request::Get, STALE_MARKER, DEADLINE_US, EARLY_US)).ok()?;
        if !table.cancel(stale) {
            return None;
        }
        let later = STALE_MARKER + 1;
        let reuse = (table.submit(KEY, Request::Get, later, DEADLINE_US, EARLY_US)).ok()?;
        Some((stale, reuse, table.take(stale, DEADLINE_US)))
    }

    /// On the table as it stands, the first ticket of a reused entry reads `Gone` at any initial generation, and the second ticket names a higher generation. The table refuses the calls at the last generation alone, where the first ticket retires its entry. The proof holds each step of the table's own calls: at every initial generation the table lends one entry, takes a first request into the other and cancels it while it is queued. Below the last generation a second request then takes the first one's entry at a higher generation, and the first ticket's take at the deadline reads `Gone`. At the last generation, and there alone, the first ticket retired its entry, so the second submit finds no free entry and is refused `Busy`.
    #[kani::proof]
    #[kani::unwind(3)]
    fn a_stale_ticket_of_a_reused_entry_reads_gone() {
        let generation = kani::any();
        let mut table = Table::starting_at(ENTRIES as u32, LIMITS, generation);
        let other = table.lend(EARLY_US);
        assert!(other.is_ok(), "the table refused the lend");
        let Ok(stale) = table.submit(KEY, Request::Get, STALE_MARKER, DEADLINE_US, EARLY_US) else {
            panic!("the table refused the first submit");
        };
        assert_eq!(stale.generation, generation);
        assert!(
            table.cancel(stale),
            "the table refused the cancellation of a queued request"
        );
        let later = STALE_MARKER + 1;
        let second = table.submit(KEY, Request::Get, later, DEADLINE_US, EARLY_US);
        if generation == u64::MAX {
            assert!(
                matches!(second, Err(Refusal::Busy)),
                "the table took a second request behind a ticket of the last generation"
            );
            return;
        }
        let Ok(reuse) = second else {
            panic!("the table refused a reuse below the last generation");
        };
        assert_eq!(reuse.entry, stale.entry);
        assert!(reuse.generation > stale.generation);
        assert!(
            matches!(table.take(stale, DEADLINE_US), Taken::Gone),
            "a stale ticket read its entry's later request"
        );
        kani::cover!(
            true,
            "a second request takes the first one's entry at a higher generation"
        );
    }

    /// The same calls on the table with its planted defect: the first ticket's take returns the second request's terminal.
    #[kani::proof]
    #[kani::unwind(3)]
    fn a_planted_take_that_ignores_the_generation_reads_another_request_s_terminal() {
        let table =
            Table::starting_at(ENTRIES as u32, LIMITS, kani::any()).forgetting_generations();
        let Some((stale, reuse, read)) = stale_take(table) else {
            return;
        };
        kani::cover!(
            reuse.entry == stale.entry
                && matches!(&read, Taken::Done(done) if done.terminal().intended_us == STALE_MARKER + 1),
            "a table that forgets generations hands a stale ticket the second request's terminal"
        );
    }

    /// The planted defect by the polling side's calls, on one entry: a driven request is cancelled, answered and retired, a second request takes its entry, and the first ticket's take at the deadline returns the second request's terminal.
    #[kani::proof]
    #[kani::unwind(3)]
    fn a_planted_take_behind_a_driven_request_s_retirement_reads_the_next_request_s_terminal() {
        let mut table = Table::starting_at(1, LIMITS, kani::any()).forgetting_generations();
        let Ok(stale) = table.submit(KEY, Request::Get, STALE_MARKER, DEADLINE_US, EARLY_US) else {
            return;
        };
        let Some(Work::Start { started, submit }) = table.next(EARLY_US) else {
            return;
        };
        if !table.cancel(stale) {
            return;
        }
        let ending = Terminal::of(submit, Outcome::Cancelled, EARLY_US);
        if table.publish(started, ending, EARLY_US) != Ok(false) {
            return;
        }
        if !table.retired(started) {
            return;
        }
        let later = STALE_MARKER + 1;
        let Ok(reuse) = table.submit(KEY, Request::Get, later, DEADLINE_US, EARLY_US) else {
            return;
        };
        let read = table.take(stale, DEADLINE_US);
        kani::cover!(
            reuse.entry == stale.entry
                && reuse.generation > stale.generation
                && matches!(&read, Taken::Done(done) if done.terminal().intended_us == later),
            "a table that forgets generations hands a retired request's ticket the next request's terminal"
        );
    }
}
