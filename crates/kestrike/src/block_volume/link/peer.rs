//! The connections of one peer: its route, the dials on trial beside it, and the paths that this end leaves.
//!
//! The route moves only to a connection on which the answer to this end's own ask came, and behind every whole frame that is here from the old one. The caller's frames go out on the route alone, but for the beat of a dial.

mod turns;

pub use turns::LAST_TURNS;

use super::caller::{Event, Fault, OpenError, Stream};
use super::frame::{Ask, Format, HEADER, Kind, Reject, Seat, next_serial};
use super::queue::{Control, Entry, Left, Pass, Path, Receive, SendQueue, bank, put, reserve};
use std::time::{Duration, Instant};

/// The connections of a peer in the order of their reads: the two dials of the pair of hosts, by
/// the seat that made them, and the route or the path that failed.
pub const LOWER: usize = 0;
pub const HIGHER: usize = 1;
pub const ROUTE: usize = 2;
pub const ORDER: [usize; 3] = [ROUTE, LOWER, HIGHER];

pub struct Candidate<S> {
    path: Path<S>,
    expires: Instant,
    ask: Ask,
    /// Which route had already proved its life when this ask went out whole.
    after: Option<Ask>,
    reasked: bool,
    /// The run whose answer showed this stream while a route of that run stood and brought
    /// frames. The end that accepted a dial holds it so and keeps its route: the dialler may
    /// have given the dial up behind its answer. It takes the route when the route ends, and at
    /// the higher seat when the lower seat routes a frame on it. It has no deadline.
    shown: Option<u64>,
    /// Where the rest of the dialler's beat, which carries the ask, begins in the bank, until
    /// that ticket ends as Sent.
    beat: Option<usize>,
    /// That ticket was told ahead of its first write.
    named: bool,
}

#[derive(Clone, Copy)]
pub struct Proof {
    ask: Ask,
    run: u64,
    dial: usize,
}

pub struct Peer<S> {
    pub seat: Seat,
    /// Next roster index in read order. The roster excludes the local seat, so an index fits.
    pub next: u8,
    /// The index of this host's own dial. The peer's dial has the other.
    pub mine: usize,
    pub stream: Option<Path<S>>,
    /// The caller's places for this peer in this turn, less one for each whole frame of any kind and each invalid length. A flood of controls or of damaged frames costs a turn time as well.
    pub room: usize,
    /// The connections in the order of their next reads: the first that the last turn left unread leads. One that takes another's place keeps its own turn.
    order: [usize; 3],
    /// The route's path once a write on it has failed, until a read finds nothing more there or a trial takes the route.
    pub spent: Option<S>,
    pub rx: Receive,
    pub candidates: [Option<Candidate<S>>; 2],
    /// A connection that this end leaves, until a read finds nothing more there, and the turns
    /// that have read it since: a trial that was given up, or the old path in the place of the
    /// trial that took the route. It takes no more writes. The bank goes with it, so no trial
    /// stands in its place.
    pub given_up: [Option<(S, u8)>; 2],
    /// A staged control and one member frame per trial, or a control and the unsent dial beat.
    pub proofs: [Receive; 2],
    pub tx: SendQueue,
    /// The read of the peer's last whole frame on the route, or the turn that proved it.
    since: Option<Instant>,
    /// The last read of the route that told of silence.
    quiet: Option<Instant>,
    /// This end's first ask on the route since the last answer there, and when it was made.
    unanswered: Option<(Ask, Instant)>,
    /// Read timestamp used to judge a missed answer. It is copied from `rx.dry` when no whole frame
    /// remains buffered. The stream may still have unread bytes.
    dry: Option<Instant>,
    /// A read whose silence depends on its held frames. No stream can read past them.
    held_read: Option<(usize, Instant)>,
    /// The last dial requested; a second may displace one already under way at the peer.
    pub asked: Option<Instant>,
    /// The last proof survives even a closed route: EOF does not make an older answer fresh.
    won: Option<Proof>,
}

impl<S: Stream> Peer<S> {
    /// A peer without a connection. `rx` bytes hold the reads of its route and `proof` those of each dial, and `tx` bytes hold `queued` frames of `span` to send.
    pub fn new(
        seat: Seat,
        next: u8,
        mine: usize,
        [rx, proof, tx]: [usize; 3],
        queued: usize,
        span: usize,
    ) -> Result<Self, OpenError> {
        let mut entries = reserve(queued)?;
        entries.resize(queued, Entry::default());
        Ok(Self {
            seat,
            next,
            mine,
            stream: None,
            room: 0,
            order: ORDER,
            spent: None,
            rx: Receive::open(rx)?,
            candidates: [None, None],
            given_up: [None, None],
            proofs: [Receive::open(proof)?, Receive::open(proof)?],
            tx: SendQueue {
                bytes: bank(tx)?,
                entries,
                span,
                first: 0,
                count: 0,
                sent: 0,
            },
            since: None,
            quiet: None,
            unanswered: None,
            dry: None,
            held_read: None,
            asked: None,
            won: None,
        })
    }

    fn end(&mut self, format: Format, fault: Fault, hear: &mut impl FnMut(Event<'_>)) {
        self.stream = None;
        self.since = None;
        self.unanswered = None;
        hear(Event::SendsEnd(self.seat, fault));
        while self.tx.count != 0 {
            let id = format.ticket(self.seat, self.tx.entries[self.tx.first].serial);
            hear(Event::NotSent(id, self.tx.sent, &self.tx.head()[HEADER..]));
            self.tx.pop();
        }
    }

    /// Ends the path on a failed write. What the peer had sent is still read from it.
    pub fn fail(&mut self, format: Format, fault: Fault, hear: &mut impl FnMut(Event<'_>)) {
        self.spent = self.stream.take().map(|path| path.stream);
        self.end(format, fault, hear);
    }

    pub fn candidate(
        &mut self,
        i: usize,
        stream: S,
        ask: Ask,
        expires: Instant,
        beat: Option<usize>,
    ) {
        self.candidates[i] = Some(Candidate {
            path: Path {
                stream,
                control: Control {
                    ask: beat.is_none().then_some(ask),
                    ..Control::default()
                },
            },
            expires,
            ask,
            after: None,
            reasked: false,
            shown: None,
            beat,
            named: false,
        });
    }

    /// Ends a trial. What its reads brought whole stays in its bank to be handed out, and where
    /// the end is this end's choice the stream stays to be read out.
    fn end_candidate(
        &mut self,
        i: usize,
        format: Format,
        fault: Fault,
        hear: &mut impl FnMut(Event<'_>),
    ) {
        let trial = self.candidates[i].take().unwrap();
        let chosen = !matches!(fault, Fault::Eof | Fault::Read(_) | Fault::BadFrame);
        hear(Event::CandidateSendsEnd(self.seat, fault));
        let proof = &mut self.proofs[i];
        if let Some(rest) = trial.beat {
            let id = format.ticket(self.seat, trial.ask.0);
            let body = &proof.bytes[proof.limit + HEADER..];
            hear(Event::NotSent(id, rest - proof.limit, body));
            proof.limit = proof.bytes.len();
        }
        if chosen {
            self.given_up[i] = Some((trial.path.stream, 0));
        }
    }

    pub fn staged(
        &self,
        i: usize,
        format: Format,
        span: fn(&Receive) -> &[u8],
    ) -> Option<Result<usize, Reject>> {
        format.extent(span(&self.proofs[i]))
    }

    /// Lets connections `i` and `j` keep their turns where each takes the other's place.
    pub fn trade(&mut self, i: usize, j: usize) {
        for at in &mut self.order {
            *at = match *at {
                at if at == i => j,
                at if at == j => i,
                at => at,
            };
        }
    }

    pub fn tear(&mut self, hear: &mut impl FnMut(Event<'_>)) {
        if !self.rx.all().is_empty() {
            hear(Event::PartialInput(self.seat, self.rx.all().len()));
            self.rx.reset(&[]);
        }
    }

    /// Hands out what an earlier turn left here.
    pub fn release(
        &mut self,
        format: Format,
        last: &mut u64,
        pass: &mut Pass,
        now: &mut impl FnMut() -> Instant,
        hear: &mut impl FnMut(Event<'_>),
    ) {
        self.rx.release(pass.cutoff);
        self.hear_route(format, last, pass, now, hear);
        for i in [LOWER, HIGHER] {
            self.proofs[i].release(pass.cutoff);
            self.hear_trial(i, format, last, pass, now, hear);
        }
        if let Some((i, at)) = self.held_read.take() {
            self.finish_read(i, at, format, hear);
        }
    }

    /// Reads connection `i` once and hands out what came whole. Closes it where this end leaves it
    /// and the read found nothing, and ends a trial without an answer whose time was over ahead of
    /// a read that tells of silence. Returns false where the turn had no time for it.
    pub fn visit(
        &mut self,
        i: usize,
        format: Format,
        last: &mut u64,
        pass: &mut Pass,
        now: &mut impl FnMut() -> Instant,
        hear: &mut impl FnMut(Event<'_>),
    ) -> bool {
        let (stream, bank) = if i == ROUTE {
            let route = self.stream.as_mut().map(|path| &mut path.stream);
            (self.spent.as_mut().or(route), &mut self.rx)
        } else {
            let trial = self.candidates[i].as_mut();
            let trial = trial.map(|trial| &mut trial.path.stream);
            let given_up = self.given_up[i].as_mut().map(|(stream, _)| stream);
            (trial.or(given_up), &mut self.proofs[i])
        };
        let Some(stream) = stream else { return false };
        pass.asked = self.unanswered.filter(|_| i == ROUTE).map(|(_, at)| at);
        let prior = pass.read.take();
        let left = bank.fill(stream, self.room, pass, now);
        // Another stream's read says nothing about this one when no byte fits the visit.
        let quiet = pass.read.filter(|&at| past(bank.coming, at, pass.owed));
        pass.read = pass.read.or(prior);
        let out = match left {
            Ok(Left::Unread) => return false,
            Ok(left) => matches!(left, Left::Nothing),
            Err(fault) => {
                if i != ROUTE && self.candidates[i].is_some() {
                    self.end_candidate(i, format, fault, hear);
                } else if i == ROUTE && self.spent.is_none() {
                    self.end(format, fault, hear);
                }
                true
            }
        };
        if i == ROUTE {
            if out {
                self.spent = None;
            }
            self.hear_route(format, last, pass, now, hear);
        } else {
            self.hear_trial(i, format, last, pass, now, hear);
            // Before our beat goes whole the acceptor can send only its header-sized ask. A
            // partial frame that fills that space cannot be its ask. Return the unfinished beat
            // and keep reading the stream with the whole bank, including this prefix.
            let bank = &self.proofs[i];
            if self.candidates[i]
                .as_ref()
                .is_some_and(|t| t.beat.is_some())
                && bank.all().len() == bank.limit
                && format.extent(bank.all()).is_none()
            {
                self.end_candidate(i, format, Fault::AbortedSend, hear);
            }
        }
        if let Some(at) = quiet {
            self.finish_read(i, at, format, hear);
        }
        if i != ROUTE && out {
            self.given_up[i] = None;
        }
        true
    }

    /// Judges silence at the read, but only after checking the frames it brought whole.
    fn finish_read(
        &mut self,
        i: usize,
        at: Instant,
        format: Format,
        hear: &mut impl FnMut(Event<'_>),
    ) {
        let frame = if i == ROUTE {
            format.extent(self.rx.all())
        } else {
            self.staged(i, format, Receive::all)
        };
        if matches!(frame, Some(Ok(_))) {
            self.held_read = Some((i, at));
        } else if i == ROUTE {
            self.quiet = Some(at);
        } else if frame.is_none()
            && let Some(trial) = &self.candidates[i]
            && trial.shown.is_none()
            && at >= trial.expires
        {
            self.end_candidate(i, format, Fault::Unanswered, hear);
        }
    }

    /// Whether the route carried nothing one way for the bound: reads found no whole frame on it, or not
    /// the answer to this end's ask. A read that finds nothing says that the answer is missed. So does a
    /// row of reads over the bound that each filled their room or, once the answer is late, that each
    /// brought bytes: the answer can still be unread behind them. A read that was not made, since a frame
    /// had no place, says nothing.
    fn stalled(&self, owed: Duration) -> bool {
        let asked = self.unanswered.map(|(_, at)| at);
        [self.since.zip(self.quiet), asked.zip(self.dry)]
            .into_iter()
            .flatten()
            .any(|(since, read)| past(Some(since), read, owed))
    }

    /// Asks on the route. An ask that still waits there for its write is this one.
    fn ask(&mut self, last: &mut u64, at: Instant) {
        let Some(path) = &mut self.stream else { return };
        if path.control.ask.is_none() {
            path.control.ask = next_serial(last).map(Ask);
        }
        if let Some(ask) = path.control.ask {
            self.unanswered.get_or_insert((ask, at));
        }
    }

    /// Hands out what the route's bank holds whole, for as long as the turn has time.
    fn hear_route(
        &mut self,
        format: Format,
        last: &mut u64,
        pass: &mut Pass,
        now: &mut impl FnMut() -> Instant,
        hear: &mut impl FnMut(Event<'_>),
    ) {
        let mut progress = false;
        while let Some(extent) = format.extent(self.rx.due())
            && (self.room != 0 || extent.is_ok())
            && now() < pass.cutoff
        {
            self.room = self.room.saturating_sub(1);
            let start = self.rx.start;
            let checked = extent.and_then(|n| {
                self.rx.start += n;
                format.check(self.seat, &self.rx.bytes[start..start + n])
            });
            match checked {
                Ok(word) => {
                    if let (Some(ask), Some(path)) = (word.question(), &mut self.stream) {
                        path.control.reply(ask);
                        // A peer that heard nothing on its route for its bound asks there. The
                        // answer to an ask of this end's own tells whether its bytes still arrive,
                        // which no write does: a socket can take them and bring none.
                        if self.unanswered.is_none() {
                            self.ask(last, now());
                        }
                    }
                    if matches!(word.kind, Kind::Answer)
                        && self
                            .unanswered
                            .is_some_and(|(ask, _)| ask.0 <= word.id.serial)
                    {
                        self.unanswered = None;
                    }
                    progress = true;
                    let frame = &self.rx.bytes[start..self.rx.start];
                    format.hand(self.seat, word, frame, hear);
                }
                Err(why) => {
                    hear(Event::Rejected(self.seat, why));
                    if why.loses_boundary() {
                        // The next boundary cannot be trusted; the rest is not a frame queue.
                        self.rx.reset(&[]);
                        if self.spent.take().is_none() {
                            self.end(format, Fault::BadFrame, hear);
                        }
                        break;
                    }
                }
            }
        }
        if progress && self.stream.is_some() {
            self.since = self.rx.seen;
            self.rx.coming = None;
        }
        let held = format.whole(self.rx.all());
        if !held {
            self.dry = self.rx.dry;
        }
        pass.open &= !held;
    }

    /// Hands out what trial `i` holds whole, for as long as the turn has time, and marks the
    /// trial where it is to take the route.
    fn hear_trial(
        &mut self,
        i: usize,
        format: Format,
        last: &mut u64,
        pass: &mut Pass,
        now: &mut impl FnMut() -> Instant,
        hear: &mut impl FnMut(Event<'_>),
    ) {
        let stalled = self.stalled(pass.owed);
        while let Some(extent) = self.staged(i, format, Receive::due)
            && (self.room != 0 || extent.is_ok())
            && now() < pass.cutoff
        {
            self.room = self.room.saturating_sub(1);
            let bank = &mut self.proofs[i];
            let mut trial = self.candidates[i].as_mut();
            let checked = extent.and_then(|n| {
                let word = format.check(self.seat, &bank.due()[..n])?;
                if let (Some(ask), Some(trial)) = (word.question(), trial.as_deref_mut()) {
                    trial.path.control.reply(ask);
                }
                Ok((word, n))
            });
            let (word, n) = match checked {
                Ok(frame) => frame,
                Err(reason) => {
                    hear(Event::Rejected(self.seat, reason));
                    match extent {
                        Ok(n) if !reason.loses_boundary() => bank.start += n,
                        _ => {
                            bank.reset(&[]); // No boundary for a suffix.
                            self.given_up[i] = None;
                        }
                    }
                    if trial.is_some() {
                        self.end_candidate(i, format, Fault::BadFrame, hear);
                    }
                    continue;
                }
            };
            format.hand(self.seat, word, &bank.due()[..n], hear);
            bank.start += n;
            let Some(trial) = trial else { continue };
            if let Some(run) = trial.shown {
                // A frame that the dialler routes here shows that it took this dial. The lower
                // seat's dial is the one that stays, so the lower seat follows the higher
                // one only off a route that carried nothing one way for a bound.
                if matches!(word.kind, Kind::Member)
                    && self.won.is_some_and(|won| won.run == run)
                    && (i == LOWER || stalled)
                {
                    self.promote(i, format, hear);
                }
                continue;
            }
            if !matches!(word.kind, Kind::Answer)
                || trial.ask.0 != word.id.serial
                || trial.path.control.ask.is_some()
                || trial.beat.is_some()
            {
                continue;
            }
            let at = now();
            if let Some(won) = self.won {
                if won.run != word.id.run && trial.after != Some(won.ask) {
                    // The old reply could have left before the present life answered at all.
                    if trial.reasked || at >= trial.expires {
                        self.end_candidate(i, format, Fault::Unanswered, hear);
                    } else if let Some(serial) = next_serial(last) {
                        trial.ask = Ask(serial);
                        trial.path.control.ask = Some(trial.ask);
                        trial.reasked = true;
                    } else {
                        self.end_candidate(i, format, Fault::NoSerial, hear);
                    }
                    continue;
                }
                if won.run == word.id.run && self.stream.is_some() && !stalled {
                    if i != self.mine {
                        trial.shown = Some(won.run);
                        continue;
                    }
                    // A route that carries both ways is left only for the lower seat's dial,
                    // which is the one that stays where both are shown inside one life.
                    if i == HIGHER || won.dial == LOWER {
                        self.end_candidate(i, format, Fault::Superseded, hear);
                        continue;
                    }
                }
            }
            trial.shown = Some(word.id.run);
            self.promote(i, format, hear);
        }
        pass.open &= !matches!(self.staged(i, format, Receive::all), Some(Ok(_)));
        // The bank of the route has what came behind the frame that moved it.
        self.hear_route(format, last, pass, now, hear);
    }

    /// Gives the route to trial `i`, which has been shown. Writes go there from here on. Its place
    /// is that of the old path now, which this end still reads.
    fn promote(&mut self, i: usize, format: Format, hear: &mut impl FnMut(Event<'_>)) {
        let trial = self.candidates[i].take().unwrap();
        let run = trial.shown.unwrap();
        let old = self.spent.take();
        let old = old.or(self.stream.take().map(|path| {
            self.end(format, Fault::Superseded, hear);
            path.stream
        }));
        debug_assert!(format.extent(self.rx.all()).is_none());
        if old.is_none() {
            self.tear(hear);
        }
        self.given_up[i] = old.map(|stream| (stream, 0));
        self.trade(i, ROUTE);
        self.rx.exchange(&mut self.proofs[i]);
        self.won = Some(Proof {
            ask: trial.ask,
            run,
            dial: i,
        });
        // The dial that was asked for is this connection. Behind the peer's dial it may
        // still be under way, and a second one would displace it at the peer.
        if i == self.mine {
            self.asked = None;
        }
        self.stream = Some(trial.path);
        hear(Event::Promoted(self.seat, run));
    }

    /// Writes once on each trial, and ends one whose beat has not gone whole at its deadline: no
    /// answer to that can come. Each other one ends by a read behind it that tells of silence.
    pub fn speak(&mut self, format: Format, at: Instant, hear: &mut impl FnMut(Event<'_>)) {
        for i in [LOWER, HIGHER] {
            let Some(trial) = &mut self.candidates[i] else {
                continue;
            };
            if at >= trial.expires && trial.beat.is_some() {
                self.end_candidate(i, format, Fault::Unanswered, hear);
                continue;
            }
            let path = &mut trial.path;
            let sent_after = self.won.map(|proof| proof.ask);
            let Some(rest) = trial.beat else {
                match path.control.flush(&mut path.stream, format) {
                    Ok(Some(true)) => trial.after = sent_after,
                    Ok(_) => (),
                    Err(fault) => self.end_candidate(i, format, fault, hear),
                }
                continue;
            };
            let proof = &mut self.proofs[i];
            let id = format.ticket(self.seat, trial.ask.0);
            if !trial.named {
                trial.named = true;
                hear(Event::Dialling(id));
            }
            match put(&mut path.stream, &proof.bytes[rest..]) {
                Ok(0) => (),
                Ok(n) if rest + n == proof.bytes.len() => {
                    trial.beat = None;
                    trial.after = sent_after;
                    proof.limit = proof.bytes.len();
                    hear(Event::Sent(id));
                }
                Ok(n) => {
                    trial.beat = Some(rest + n);
                    hear(Event::PartialSend(id, rest + n - proof.limit));
                }
                Err(fault) => self.end_candidate(i, format, fault, hear),
            }
        }
    }
}

fn past(then: Option<Instant>, now: Instant, bound: Duration) -> bool {
    then.is_none_or(|then| now.saturating_duration_since(then) >= bound)
}
