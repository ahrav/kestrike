//! What one turn does with the connections of a peer: which of them it reads and in which order, the write on the route, and the dial that it asks for.

use super::super::caller::{Event, Stream};
use super::super::frame::Format;
use super::super::queue::{Pass, Receive, put};
use super::{HIGHER, LOWER, ORDER, Peer, ROUTE, past};
use std::time::{Duration, Instant};

/// Turns that read a connection which this end leaves before this host's next dial has its place: the old path of a route that has moved, and a trial that was given up. A peer that has left a path sends nothing more there, so its sockets hold only what it sent last, and this many turns take as many times the places of one. A path that brings frames behind them is in use by a sender that learns of its end by the close.
///
/// No frame that came whole is lost by it: a place is taken only while no whole frame of it is here, so what goes with it is bytes that no read brought and the front of one frame.
pub const LAST_TURNS: u8 = 8;

impl<S: Stream> Peer<S> {
    /// Drops each connection with all that waits on it, and keeps the memory. No event tells of it.
    pub fn restart(&mut self) {
        // Each field by its name, so that none of a later form stays behind from the old run.
        let Peer {
            seat: _,
            next: _,
            mine: _,
            stream,
            room,
            order,
            spent,
            rx,
            candidates,
            given_up,
            proofs,
            tx,
            since,
            quiet,
            unanswered,
            dry,
            held_read,
            asked,
            won,
        } = self;
        (*stream, *spent) = (None, None);
        (*candidates, *given_up) = ([None, None], [None, None]);
        for bank in [rx].into_iter().chain(proofs) {
            bank.reset(&[]);
            bank.limit = bank.bytes.len();
        }
        (tx.first, tx.count, tx.sent) = (0, 0, 0);
        (*since, *quiet, *held_read) = (None, None, None);
        (*unanswered, *dry) = (None, None);
        (*asked, *won) = (None, None);
        (*room, *order) = (0, ORDER);
    }

    /// Whether there is a connection `i` to read, on trial or not.
    pub fn open(&self, i: usize) -> bool {
        if i == ROUTE {
            self.stream.is_some() || self.spent.is_some()
        } else {
            self.candidates[i].is_some() || self.given_up[i].is_some()
        }
    }

    /// Whether a connection of side `i`, or a frame that it left, still needs the bank.
    pub fn taken(&self, i: usize, format: Format) -> bool {
        let given_up = self.given_up[i].as_ref();
        self.candidates[i].is_some()
            || given_up.is_some_and(|(_, turns)| *turns < LAST_TURNS)
            || self.staged(i, format, Receive::all).is_some()
    }

    /// Gives the route, once it has ended, to a dial of the same life that was shown beside it. What came whole on either goes out ahead of that, and so does a length over the limit, so that each bank holds a part of one frame at most.
    pub fn succeed(&mut self, format: Format, hear: &mut impl FnMut(Event<'_>)) {
        let shown = |i: &usize| {
            let run = self.candidates[*i].as_ref().and_then(|trial| trial.shown);
            let life = run.is_some() && run == self.won.map(|won| won.run);
            life && self.staged(*i, format, Receive::all).is_none()
        };
        if self.stream.is_none()
            && format.extent(self.rx.all()).is_none()
            && let Some(i) = [LOWER, HIGHER].into_iter().find(shown)
        {
            self.promote(i, format, hear);
        }
    }

    /// Reads each connection once, as long as there is a place and time, and hands out what each read brings ahead of the next one. The next turn begins at the first one that this leaves unread. So each is read within as many turns with a place and time as there are connections.
    pub fn receive(
        &mut self,
        format: Format,
        last: &mut u64,
        pass: &mut Pass,
        now: &mut impl FnMut() -> Instant,
        hear: &mut impl FnMut(Event<'_>),
    ) {
        let unread = (0..ORDER.len()).find(|n| {
            let i = self.order[*n];
            let leaves = i != ROUTE && self.given_up[i].is_some();
            if !self.open(i) {
                return false;
            }
            if self.room == 0 || !self.visit(i, format, last, pass, now, hear) {
                return true;
            }
            if leaves && let Some((_, turns)) = &mut self.given_up[i] {
                *turns = turns.saturating_add(1);
            }
            false
        });
        match unread {
            Some(n) => self.order.rotate_left(n),
            None => self.order = ORDER,
        }
    }

    /// Reads dial `i` once more where this end leaves it, since most often the read ahead had all. An empty one says so without a place, where the turn's reads have used them all.
    pub fn look(
        &mut self,
        i: usize,
        format: Format,
        last: &mut u64,
        pass: &mut Pass,
        now: &mut impl FnMut() -> Instant,
        hear: &mut impl FnMut(Event<'_>),
    ) {
        let part = self.staged(i, format, Receive::all).is_none();
        if self.given_up[i].is_some() && (self.room != 0 || pass.read.is_some() && part) {
            self.visit(i, format, last, pass, now, hear);
        }
    }

    /// Reads the route on where this end's ask has no answer for the bound, until that comes or a read finds nothing: once without a place, and once more for each place that is left, but no more often than the route's bank has room for a longest frame.
    pub fn seek(
        &mut self,
        format: Format,
        last: &mut u64,
        pass: &mut Pass,
        now: &mut impl FnMut() -> Instant,
        hear: &mut impl FnMut(Event<'_>),
    ) {
        let most = self.rx.bytes.len() / self.tx.span;
        for _ in 0..most.min(self.room.saturating_add(1)) {
            let late = self.unanswered.zip(pass.read);
            let late = late.is_some_and(|((_, asked), read)| past(Some(asked), read, pass.owed));
            if !late || self.stalled(pass.owed) || !self.visit(ROUTE, format, last, pass, now, hear)
            {
                break;
            }
        }
    }

    /// Holds the peer to the bound. Returns whether to start one dial; a dial on trial is that one. With the dial the link asks on the route that owes: one that still carries both ways can answer ahead of the dial, and is then kept.
    pub fn overdue(&mut self, format: Format, owed: Duration, at: Instant, last: &mut u64) -> bool {
        if self.stream.is_some() {
            self.since.get_or_insert(at);
        }
        let overdue = !self.taken(self.mine, format)
            && (self.stream.is_none() || self.stalled(owed))
            && past(self.asked, at, owed);
        if overdue {
            self.asked = Some(at);
            self.ask(last, at);
            // The dial wants the place of a path that this end leaves. A peer that still sends there learns by its end that it has no route, also where the dial fails.
            self.given_up[self.mine] = None;
        }
        overdue
    }

    pub fn flush(&mut self, format: Format, hear: &mut impl FnMut(Event<'_>)) {
        let Some(path) = &mut self.stream else { return };
        // One ask and one answer go ahead of the head of the queue. Then it has the next room ahead of any newer control, and once it has begun ahead of all, over as many turns as it takes until it is whole.
        while self.tx.sent == 0
            && (path.control.first() || self.tx.count == 0 && path.control.pending())
        {
            match path.control.flush(&mut path.stream, format) {
                Err(fault) => return self.fail(format, fault, hear),
                Ok(None) => return,
                Ok(Some(_)) => {}
            }
        }
        if self.tx.count != 0 {
            let id = format.ticket(self.seat, self.tx.entries[self.tx.first].serial);
            let frame = self.tx.head();
            let len = frame.len();
            match put(&mut path.stream, &frame[self.tx.sent..]) {
                Ok(0) => (),
                Ok(n) => {
                    self.tx.sent += n;
                    if self.tx.sent == len {
                        self.tx.pop();
                        path.control.went(self.tx.count != 0);
                        hear(Event::Sent(id));
                    } else {
                        hear(Event::PartialSend(id, self.tx.sent));
                    }
                }
                Err(fault) => self.fail(format, fault, hear),
            }
        }
    }
}
