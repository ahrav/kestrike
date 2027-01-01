//! Bounded byte frames on a fixed roster of nonblocking streams. Only a complete frame under the expected lineage, version and sending seat can lend a body.
//!
//! A connection carries the route once it is shown to carry both ways. Each end sends an ask with a number of its own when it takes a stream, the dialler inside its first beat, and books an answer to each newer ask of the peer, on the stream that brought it, for as long as it still writes there. A newer ask can replace an answer that has not started. If an answer is partly written, it finishes; a newer ask heard during that write is not booked then. The answer to an end's own ask shows the stream at that end. It shows passage, and neither the authority nor the present life of the sender: the caller checks those.
//!
//! The caller hears frames in the order in which they came whole here, over all peers, so that what one frame says of a peer is known ahead of a later one that rests on that peer. For that all whole frames of a read go out ahead of the next read of any stream. The reads of a turn bring no more frames of a peer than the caller has places for, whatever their kind and over all its connections: what has none stays in the kernel.
//!
//! Each open connection of a peer has its turn, whatever it is to this end: the route, a dial of either host on trial, or a path that this end leaves. A turn reads each of them once, and where its time or the peer's places end on the way, the next one begins at the first that it left unread. The peers have their turns in the same way. So no connection waits on what another one brings, and a frame of an old path can be heard behind one of a newer connection. Which of them has the route is another question: the caller's frames go there alone, and from the frame on that shows it. A trial carries this end's beat and the link's own ask and answer.
//!
//! Only a read says that a peer is silent, and it does so where it finds nothing. One that brings bytes, however few, leaves it open, since more can be there: the next turn reads on. A peer whose bytes keep coming for as long as the bound, and no frame that it owes, is as good as silent. A turn that leaves a connection unread, for want of a place or of time, neither renews nor ends it.
//!
//! A route can bring the peer's frames and lose this end's, and no write tells: a socket can take bytes that never arrive. A peer that hears nothing for its bound asks on the route. This end then asks back, and where reads bring no answer for the bound, it takes its own bytes for lost, although the answer can still be unread there. That counts as the peer's silence does: a dial starts, and the route goes to it once it is shown. A turn that finds the answer late reads on, since a read that brings bytes does not say that they were all. From when a queued frame of the caller is the head of its queue and has not begun, one ask of the link and one answer can still go ahead of it, and then it goes ahead of the next ones. So neither the caller's queue nor a peer that asks without end keeps the other kind here. A frame that has begun has the next room until it is whole. The head of the queue has it against those two alone: a frame that the caller sends at once can pass it whenever no ask or answer waits and the head has not begun.
//!
//! How soon each goes out rests on the room of the stream, and was played and not proved. One ask, one answer and one longest frame are `94 + 47 + max_body` bytes. The timed plays had one peer on one connection, and one turn in each slot with places for all that came. Each frame was processed in the slot that read it. The external bounds check drew 4- and 12-slot timeouts and included one fixed 123-slot case. The in-module scripted room test asked every 120 ms with a 123 ms link timeout. The two-host plays checked no minimum gap between received asks. On a route that goes on, with that many usable bytes left by the caller's sends at once in every stretch as long as the bound, and room that a turn leaves unused carried forward, the observed limit was two bounds for an ask that is booked, a pending answer and the head of the queue. For a frame that the caller offers at once in each turn, behind an empty queue and to a stream that takes it whole or not at all, it was three bounds where `max_body` is 47 or more, since an ask and an answer can go ahead of it in each bound and once more. Below 47 it was four: an ask is booked behind the writes of its turn, and the next turn can give it the room from which the frame has just come back. The cases of this module have bodies of 0 and 8 bytes there; plays outside it showed the limit from 47 on. These time limits are observations. With less room one of them can keep another one here for good, and one promise is left: the link ends no route for its silence. A route goes only with a fault of its stream, which a frame sent at once and taken in part is too, or to a connection that was shown beside it.
//!
//! Both ends need this rule. The frames of an end that only answers keep the other one content, so a pair stays one-way where the end that is not heard is of a build without it. A route that is only idle answers and stays: two hosts with nothing to say pay a dial for each bound and no route.
//!
//! A connection that this end leaves is read until the stream itself says that nothing more is there, or until a newer one wants its place, this host's own dial behind [`LAST_TURNS`] alone. What no read has brought is not received: it goes with a connection that is closed then, that ends by itself or that brings damage, as on a cut cable, and the caller's peer has to repeat it. That is at most what the sockets of the two ends hold, the front of one frame, and what this end had read behind a frame whose length or seal is bad. A link gives no word that a frame arrived.

mod caller;
mod frame;
#[cfg(test)]
mod frame_tests;
mod peer;
#[cfg(test)]
mod peer_tests;
mod queue;
#[cfg(test)]
mod queue_tests;
#[cfg(test)]
mod route_tests;
#[cfg(test)]
mod turn_tests;

pub use caller::{
    AttachError, Event, Fault, Limits, NowError, OpenError, Packet, Seats, SendRefusal, Stream,
    Turn, Unsent,
};
pub use frame::{FrameId, Reject, Seat, Ticket};
pub use peer::LAST_TURNS;

use super::format::Lineage;
use crate::storage::{Crc32c, EngineBudget};
use frame::{Ask, BEAT, FAMILY, Format, HEADER, next_serial};
use peer::{HIGHER, LOWER, ORDER, Peer};
use queue::{Entry, Pass, Receive, reserve};
use std::io::{ErrorKind, IoSlice};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// Each peer owns one receive queue, one send queue and scratch for proving two replacement paths. None of them is rebooked on reattachment.
pub struct Link<S = TcpStream> {
    format: Format,
    last: u64,
    owed: Duration,
    peers: Vec<Peer<S>>,
    /// Last peer in read order. An open peer left unread keeps its place even without a grant.
    tail: usize,
}

impl<S: Stream> Link<S> {
    /// The bytes of the receive bank and of the send queue of one peer, and all that the open charges for it.
    fn sizes(limits: Limits) -> Option<[usize; 3]> {
        let span = HEADER.checked_add(limits.max_body as usize)?;
        let rx = limits.frames_per_turn.checked_add(1)?.checked_mul(span)?;
        let tx = limits.queued.checked_mul(span)?;
        let entries = limits.queued.checked_mul(size_of::<Entry>())?;
        let each = size_of::<Peer<S>>()
            .checked_add(rx)?
            .checked_add(span.checked_add(HEADER)?.checked_mul(2)?)?
            .checked_add(tx)?
            .checked_add(entries)?;
        Some([rx, tx, each])
    }

    /// What an [`open`](Self::open) for `peers` peers charges, for the bill ahead of it.
    pub fn bytes(limits: Limits, peers: usize) -> Option<usize> {
        let [.., each] = Self::sizes(limits)?;
        each.checked_mul(peers)
    }

    /// Opens a link of the seat `local` to each seat of `roster` in the memory that it charges to `budget`. A refused open leaves the budget as it was.
    ///
    /// # Errors
    ///
    /// `Roster` if a seat stands there twice or is the local one, `Bounds` if a send queue or a read has room for no frame or the bytes pass `usize`, `Heap` if the budget is short, and `Memory` if the allocator refuses.
    pub fn open(
        lineage: Lineage,
        local: Seat,
        run: u64,
        roster: &[Seat],
        limits: Limits,
        budget: &mut EngineBudget,
    ) -> Result<Self, OpenError> {
        let mut seen = Seats::default();
        seen.add(local);
        for &seat in roster {
            if seen.contains(seat) {
                return Err(OpenError::Roster);
            }
            seen.add(seat);
        }
        if limits.queued == 0 || limits.frames_per_turn == 0 {
            return Err(OpenError::Bounds);
        }
        let max_body = limits.max_body as usize;
        let span = HEADER + max_body;
        let proof = HEADER + span;
        let sizes = Self::sizes(limits).ok_or(OpenError::Bounds)?;
        let [rx, tx, each] = sizes;
        let total = each.checked_mul(roster.len()).ok_or(OpenError::Bounds)?;
        let mut charged = *budget;
        charged.charge(total).map_err(OpenError::Heap)?;
        let mut peers = reserve(roster.len())?;
        for &seat in roster {
            let next = ((peers.len() + 1) % roster.len()) as u8;
            let mine = if local.0 < seat.0 { LOWER } else { HIGHER };
            let banks = [rx, proof, tx];
            peers.push(Peer::new(seat, next, mine, banks, limits.queued, span)?);
        }
        *budget = charged;
        Ok(Self {
            format: Format {
                crc: Crc32c::detect(),
                local,
                lineage,
                run,
                max_body,
            },
            last: 0,
            owed: Duration::from_millis(limits.owed_ms.get().into()),
            peers,
            tail: roster.len().saturating_sub(1),
        })
    }

    /// Drops each connection with all that waits on it, and goes on under `run` in the memory of the open. The caller hears no event for it: what waits here was said by the run that has ended.
    pub fn restart(&mut self, run: u64) {
        (self.format.run, self.last) = (run, 0);
        for peer in &mut self.peers {
            peer.restart();
        }
    }

    /// Takes an accepted stream on trial, with its ask ready for the first write, even with no input. `at` is the handoff on the same clock as `turn`. A staged frame keeps the trial's place; otherwise a new offer can displace it and `Some` counts the torn bytes. A connection that this end leaves and still reads takes the place of this host's own dial, where that is free, and closes otherwise.
    pub fn attach(
        &mut self,
        seat: Seat,
        stream: S,
        at: Instant,
    ) -> Result<Option<usize>, AttachError> {
        let peer = self
            .peers
            .iter_mut()
            .find(|p| p.seat == seat)
            .ok_or(AttachError::UnknownSeat)?;
        let (mine, theirs) = (peer.mine, 1 - peer.mine);
        if peer.given_up[theirs].is_some() && !peer.taken(mine, self.format) {
            peer.given_up.swap(mine, theirs);
            peer.proofs.swap(mine, theirs);
            peer.trade(mine, theirs);
        }
        if peer.staged(theirs, self.format, Receive::all).is_some() {
            return Err(AttachError::CandidateBusy);
        }
        let expires = at.checked_add(self.owed).ok_or(AttachError::Deadline)?;
        stream.prepare().map_err(AttachError::Stream)?;
        let ask = Ask(next_serial(&mut self.last).ok_or(AttachError::NoSerial)?);
        let displaced = peer.candidates[theirs]
            .take()
            .map(|_| peer.proofs[theirs].all().len());
        peer.given_up[theirs] = None;
        peer.proofs[theirs].reset(&[]);
        peer.candidate(theirs, stream, ask, expires, None);
        Ok(displaced)
    }

    /// Takes the stream of this host's own dial on trial, including without a route. The first whole write is the sealed beat carrying its ask. That ticket ends as `Sent` or `NotSent`; neither a kernel take nor an unrelated frame proves the route. A connection that this end leaves keeps this place until it is read out, for [`LAST_TURNS`] at most, and so does a frame that it brought until it is handed out.
    pub fn dialled(
        &mut self,
        seat: Seat,
        stream: S,
        beat: &[u8],
        at: Instant,
    ) -> Result<Ticket, AttachError> {
        let index = self
            .peers
            .iter()
            .position(|p| p.seat == seat)
            .ok_or(AttachError::UnknownSeat)?;
        let peer = &self.peers[index];
        let mine = peer.mine;
        if peer.taken(mine, self.format) {
            return Err(AttachError::CandidateBusy);
        }
        if beat.len() > self.format.max_body {
            return Err(AttachError::Beat(SendRefusal::OverLimit));
        }
        let expires = at.checked_add(self.owed).ok_or(AttachError::Deadline)?;
        stream.prepare().map_err(AttachError::Stream)?;
        let ticket = self.next_ticket(seat).map_err(AttachError::Beat)?;
        let peer = &mut self.peers[index];
        // The bank has room for a longest frame and a header, so the peer's ask fits ahead.
        let proof = &mut peer.proofs[mine];
        proof.reset(&[]);
        peer.given_up[mine] = None;
        proof.limit = proof.bytes.len() - HEADER - beat.len();
        let (head, body) = proof.bytes[proof.limit..].split_at_mut(HEADER);
        head.copy_from_slice(&self.format.header(BEAT, ticket.id, beat));
        body.copy_from_slice(beat);
        let rest = Some(proof.limit);
        peer.candidate(mine, stream, Ask(ticket.id.serial), expires, rest);
        Ok(ticket)
    }

    /// Names the places that the caller has free for packets of `from` in the next turn. They end with that turn: a peer without a call since the last one has none. Each whole frame takes one, a control or a damaged one too, and so does a length over the limit. A read lets no more come whole than have one. The place of a frame that an earlier turn left here has to stay free. Without a place the link reads nothing of this peer: its bytes stay in the kernel, the turn tells nothing of its silence, and sending to it goes on. Where the places of a turn are used, a last look at a path that is to close can still bring a part of one frame. Returns false for a seat off the roster.
    pub fn room(&mut self, from: Seat, places: usize) -> bool {
        let peer = self.peers.iter_mut().find(|p| p.seat == from);
        peer.map(|peer| peer.room = places).is_some()
    }

    fn sending(&self, to: Seat, body: &[u8]) -> Result<usize, SendRefusal> {
        let index = self
            .peers
            .iter()
            .position(|p| p.seat == to)
            .ok_or(SendRefusal::UnknownSeat)?;
        if self.peers[index].stream.is_none() {
            return Err(SendRefusal::Disconnected);
        }
        if body.len() > self.format.max_body {
            return Err(SendRefusal::OverLimit);
        }
        Ok(index)
    }

    fn next_ticket(&mut self, to: Seat) -> Result<Ticket, SendRefusal> {
        let serial = next_serial(&mut self.last).ok_or(SendRefusal::NoSerial)?;
        Ok(self.format.ticket(to, serial))
    }

    /// Copies a deferrable frame to the fixed queue. Admission is not sending.
    pub fn queue(&mut self, to: Seat, body: &[u8]) -> Result<Ticket, SendRefusal> {
        let i = self.sending(to, body)?;
        if self.peers[i].tx.full() {
            return Err(SendRefusal::Full);
        }
        let ticket = self.next_ticket(to)?;
        let header = self.format.header(FAMILY, ticket.id, body);
        let peer = &mut self.peers[i];
        peer.tx.push(ticket.id.serial, header, body);
        // Admission found a route.
        peer.stream.as_mut().unwrap().control.hold();
        Ok(ticket)
    }

    /// Makes one vectored write without enqueuing. It can pass wholly unsent frames of the queue whenever no ask or answer waits, and cannot split one already on the stream. One that comes back has no claim on the next room. A short positive write closes this stream so nobody can complete the prefix in a later turn. The packet's name is told as `Sending` ahead of the write, so that the record of a process that ends in the write holds it, and its outcome is returned.
    pub fn send_now(
        &mut self,
        to: Seat,
        body: &[u8],
        mut hear: impl FnMut(Event<'_>),
    ) -> Result<Ticket, NowError> {
        let i = self.sending(to, body).map_err(NowError::Refused)?;
        let ticket = self.next_ticket(to).map_err(NowError::Refused)?;
        hear(Event::Sending(ticket));
        let peer = &mut self.peers[i];
        // Admission found a route and no call since then can change it.
        let path = peer.stream.as_mut().unwrap();
        let queued = peer.tx.count != 0;
        if peer.tx.sent != 0 || path.control.first() || queued && path.control.pending() {
            return Err(NowError::Dropped(ticket, Unsent::InProgress));
        }
        let head = self.format.header(FAMILY, ticket.id, body);
        let failure = match path
            .stream
            .write_vectored(&[IoSlice::new(&head), IoSlice::new(body)])
        {
            Ok(n) if n == HEADER + body.len() => return Ok(ticket),
            Ok(n) => Unsent::Short(n),
            Err(error) if error.kind() == ErrorKind::WouldBlock => Unsent::Blocked,
            Err(error) => Unsent::Stream(error),
        };
        if matches!(failure, Unsent::Short(1..) | Unsent::Stream(_)) {
            peer.fail(self.format, Fault::AbortedSend, &mut hear);
        }
        Err(NowError::Dropped(ticket, failure))
    }

    /// Each peer gets at most five reads: one of each connection, of which there are at most three, and one more of each that this end leaves beside the route. Only a route whose answer is late gets more: `frames_per_turn` and one, and no more than there are places left and one. A peer gets its two controls at most and one queued write on the route and one write on each trial. A turn hands out what its reads brought whole, at most as many frames of a peer as the caller named places, and first of all what an earlier turn left here. Closing a peer's paths returns at most its queue depth of tickets and the dial beat's. Keep the next slot's cutoff until it starts; only a read observed before that cutoff can put new bytes ahead of it.
    ///
    /// The turn looks at its clock ahead of each read and of each frame. At the cutoff both stop: the frames of the last read stay here in their order, and the writes go on. The next turn hands those out and then reads on at the next peer. So each peer with a readable frame and a place is read within as many turns as there are peers, and each of its connections within three times as many. A turn that has no time left behind the frames of an earlier one reads nothing and does not count.
    pub fn turn(
        &mut self,
        cutoff: Instant,
        mut now: impl FnMut() -> Instant,
        mut hear: impl FnMut(Event<'_>),
    ) -> Turn {
        let mut result = Turn::default();
        let (format, last) = (self.format, &mut self.last);
        let mut pass = Pass {
            cutoff,
            owed: self.owed,
            open: true,
            asked: None,
            read: None,
            brought: false,
        };
        // One bank alone holds whole frames, since nothing is read while it does.
        for peer in &mut self.peers {
            peer.release(format, last, &mut pass, &mut now, &mut hear);
        }
        let mut prev = self.tail;
        for _ in 0..self.peers.len() {
            let at = usize::from(self.peers[prev].next);
            let peer = &mut self.peers[at];
            pass.read = None;
            peer.receive(format, last, &mut pass, &mut now, &mut hear);
            peer.flush(format, &mut hear);
            peer.succeed(format, &mut hear);
            peer.speak(format, now(), &mut hear);
            for i in [LOWER, HIGHER] {
                peer.look(i, format, last, &mut pass, &mut now, &mut hear);
            }
            peer.seek(format, last, &mut pass, &mut now, &mut hear);
            peer.room = 0;
            let end = now();
            if peer.overdue(format, self.owed, end, last) {
                result.dial.add(peer.seat);
            }
            let proof = |i, span| peer.staged(i, format, span);
            if format.extent(peer.rx.due()).is_some()
                || proof(HIGHER, Receive::due).is_some()
                || proof(LOWER, Receive::due).is_some()
            {
                result.due.add(peer.seat);
            }
            let ready = format.extent(peer.rx.all());
            if [
                ready,
                proof(HIGHER, Receive::all),
                proof(LOWER, Receive::all),
            ]
            .iter()
            .any(|frame| matches!(frame, Some(Ok(_))))
            {
                result.waiting.add(peer.seat);
            }
            if ready.is_none() && peer.stream.is_none() && peer.spent.is_none() {
                peer.tear(&mut hear);
            }
            // Keep a missed peer ahead of those served, even if its grant comes and goes. An empty roster place reached with time to spare has no connection waiting for a turn.
            let idle = pass.open && end < cutoff && !ORDER.into_iter().any(|i| peer.open(i));
            if pass.read.is_none() && !idle {
                prev = at;
            } else if prev == self.tail {
                self.tail = at;
                prev = at;
            } else if at != self.tail {
                self.peers[prev].next = peer.next;
                self.peers[at].next = self.peers[self.tail].next;
                self.peers[self.tail].next = at as u8;
                self.tail = at;
            }
        }
        result.brought = pass.brought;
        result
    }
}
