//! The worker of an armed tenure: the one thread that reads and writes the state directory for the recording disk. The
//! owner's thread picks the cache's completions and submits its Reports, and a file that it waited for would hold both
//! up. So it hands the worker one piece at a time through an [`Exchange`], and takes the answer at a later turn.
//!
//! Invariants:
//!
//! - NO-WAIT: [`Exchange::hand`] and [`Exchange::taken`] return at once, whether the worker is free, held or gone. One
//!   piece is out at a time, so the one place of each channel is free when a side fills it.
//! - IN-ORDER: the worker is done with a piece ahead of the next, and takes none behind a record that it could not
//!   confirm: the entry at the record's name can then be another writer's.
//! - STORE-LISTED: in the forms of a made mark each record of a stream states the store of this state directory, listed
//!   on this thread directly ahead of the publication. The later records of one stream's end repeat the first one's.
//! - ONE-LEDGER: in those forms each record of a stream states one reading of this state directory's ledger too, the one
//!   that this thread took ahead of the stream's first answer. The second host starts behind that answer, so each row of
//!   the reading was acknowledged ahead of the preempt. An answer to a later ask that finds another reading states null,
//!   and so does each record of that stream behind it: no one length then stands ahead of both answers. A record of the
//!   stream's end takes no reading.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use super::super::super::cell::boundary::closed;
use super::super::super::cell::exercise::{opening, record_name};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::ledger::LEDGER;
use super::super::super::cell::owner::Opened;
use super::super::super::cell::state;
use super::super::instants::{self, recorded};
use super::super::reading::launched;
use super::form::Form;
use super::records::{ASK, Answer, Ask, Pending};
use super::store::{Listing, listed};
use super::stream::LedgerRead;

/// What the owner's thread hands the worker: a look for an ask whose number is above `answered`, or a record's line.
pub(super) enum Piece {
    Look { answered: u64 },
    Record { kind: &'static str, line: String },
}

/// What the worker gives back for a piece: the ask that a look found, or whether the record is confirmed. An error is
/// the text that the owner's thread tells, and so is the text beside a confirmed record: why the store's listing in it
/// was not read whole.
pub(super) enum Done {
    Look(Result<Option<Ask>, String>),
    Record(Result<Option<String>, String>),
}

/// The owner's side. `pieces` is `None` once the exchange is closed, and `out` is set while an answer is owed. `gone` is
/// set once a piece found the worker ended, or an answer that was owed did. The recording disk's worker takes a
/// [`Piece`] and gives a [`Done`]; the worker of a tenure's instant (`instants.rs`) exchanges two types of its own
/// by the same rules.
pub(in super::super) struct Exchange<P, D> {
    pieces: Option<SyncSender<P>>,
    done: Receiver<D>,
    out: bool,
    pub(in super::super) gone: bool,
}

impl<P, D> Exchange<P, D> {
    /// `paired` is an exchange with the worker's side of it: the one place that a piece waits in, and the one place
    /// of its answer.
    pub(in super::super) fn paired() -> (Self, Receiver<P>, SyncSender<D>) {
        let (pieces, handed) = sync_channel(1);
        let (answers, done) = sync_channel(1);
        let exchange = Self {
            pieces: Some(pieces),
            done,
            out: false,
            gone: false,
        };
        (exchange, handed, answers)
    }

    /// `free` is whether the worker owes no answer, so the next piece has its place.
    pub(in super::super) fn free(&self) -> bool {
        !self.out
    }

    /// `hand` gives the worker `piece` where the exchange is [`free`](Self::free). One that finds the worker ended is
    /// dropped: the tenure's end reads that the worker ended early.
    pub(in super::super) fn hand(&mut self, piece: P) {
        debug_assert!(self.free(), "a piece is out");
        self.out = (self.pieces.as_ref()).is_some_and(|pieces| pieces.try_send(piece).is_ok());
        self.gone |= self.pieces.is_some() && !self.out;
    }

    /// `taken` is the answer that the worker has ready, if any.
    pub(in super::super) fn taken(&mut self) -> Option<D> {
        if self.free() {
            return None;
        }
        let taken = self.done.try_recv();
        self.out = matches!(taken, Err(TryRecvError::Empty));
        self.gone |= matches!(taken, Err(TryRecvError::Disconnected));
        taken.ok()
    }

    /// `awaited` waits for the answer that is owed. It is `None` where none is, and where the worker ended ahead of it.
    pub(super) fn awaited(&mut self) -> Option<D> {
        let owed = std::mem::take(&mut self.out);
        let done = owed.then(|| self.done.recv().ok()).flatten();
        self.gone |= owed && done.is_none();
        done
    }

    /// `close` lets the worker end behind the piece it has.
    pub(in super::super) fn close(&mut self) {
        self.pieces = None;
    }
}

/// What a case runs on the worker's thread ahead of each piece.
pub(super) type Ahead = Box<dyn FnMut(&Piece) + Send>;

thread_local! {
    /// The hook that the next armed tenure of this thread gives its worker. An unarmed tenure leaves it here.
    pub(super) static AHEAD: RefCell<Option<Ahead>> = const { RefCell::new(None) };
}

/// The worker's side, with the state directory and the start whose records it reads and writes. `started` is the digest of
/// that start's record as it stood at the tenure's entry, or `None` where it did not read then. `lists` is whether the
/// stream's records state the store ([`Form::made`]), and `closing` is the listing that the first record of a stream's
/// end stated, under the number of that stream's first block. `ledger` is the reading that the stream's answers share,
/// under the same number (ONE-LEDGER).
pub(super) struct Worker {
    dir: PathBuf,
    base: Base,
    ordinal: u64,
    started: Option<String>,
    lists: bool,
    closing: Option<(u64, Listing)>,
    ledger: Option<(u64, Option<LedgerRead>)>,
    pieces: Receiver<Piece>,
    done: SyncSender<Done>,
    ahead: Option<Ahead>,
}

impl Worker {
    /// `new` is a worker over `dir` for the start `ordinal` of the form `form`, with the owner's side of its exchange. The
    /// tenure's entry makes it, and it reads the start's record here and at no later time.
    pub(super) fn new(
        dir: PathBuf,
        base: Base,
        (ordinal, form): (u64, Form),
    ) -> (Exchange<Piece, Done>, Self) {
        let (exchange, handed, answers) = Exchange::paired();
        let worker = Self {
            started: launched(&dir, ordinal),
            dir,
            base,
            ordinal,
            lists: form.made(),
            closing: None,
            ledger: None,
            pieces: handed,
            done: answers,
            ahead: AHEAD.take(),
        };
        (exchange, worker)
    }

    /// `serve` answers one piece behind the other until the exchange is closed or a record is not confirmed.
    pub(super) fn serve(mut self) {
        while let Ok(piece) = self.pieces.recv() {
            if let Some(ahead) = &mut self.ahead {
                ahead(&piece);
            }
            let done = match piece {
                Piece::Look { answered } => Done::Look(self.due(answered)),
                Piece::Record { kind, line } => {
                    let (line, unlisted) = self.listing(kind, line);
                    Done::Record(self.publish(kind, &line).map(|()| unlisted))
                }
            };
            let last = matches!(done, Done::Record(Err(_)));
            if self.done.send(done).is_err() || last {
                return;
            }
        }
    }

    /// `due` is an ask above `answered`, of the start record that this tenure entered by and of the session that the
    /// start's accepted open record states. Where that open record does not stand yet, the ask stands for a later look.
    fn due(&self, answered: u64) -> Result<Option<Ask>, String> {
        let name = record_name(ASK, self.ordinal);
        let ask = recorded::<Ask>(&self.dir, ASK, self.ordinal, &self.base)?;
        let Some(ask) = ask.filter(|ask| ask.of.ask > answered) else {
            return Ok(None);
        };
        if self.started.as_ref() != Some(&ask.of.started) {
            return Err(format!(
                "{name} states another start record than its tenure entered by, or that record did not read at the entry"
            ));
        }
        let Some((open, _)) = opening(&self.dir, self.ordinal, &self.base)? else {
            return Ok(None);
        };
        if open.open == Opened::Refused || open.session != Some(ask.of.session) {
            return Err(format!(
                "{name} is of another session than the start's accepted open"
            ));
        }
        Ok(Some(ask))
    }

    /// `listing` puts the store's listing and the ledger's reading into a record of the stream, in a start whose records
    /// state them, and leaves every
    /// other record as it came. It lists the store directly ahead of the publication: for each record of a stream that
    /// runs, and for the first one of a stream's end, whose listing each later one of that end repeats. So the second
    /// listing is as near to the stream's end as this thread comes. A look for an ask waits behind a listing.
    fn listing(&mut self, kind: &str, line: String) -> (String, Option<String>) {
        if !self.lists || kind != Pending::KIND {
            return (line, None);
        }
        let mut record: Pending = serde_json::from_str(&line)
            .expect("the line that the desk made of the stream's record");
        let stated = match self.closing.take() {
            Some((first, listing)) if record.ended.is_some() && first == record.first => {
                (listing, None)
            }
            _ => listed(&self.dir),
        };
        let (listing, unlisted) = stated;
        let unlisted = unlisted.map(|why| format!("the listing of the store: {why}"));
        if record.ended.is_some() {
            self.closing = Some((record.first, listing.clone()));
        }
        record.store_files = Some(listing);
        let (ledger, unread) = self.read(record.first, record.ended.is_none());
        record.ledger = Some(ledger);
        (instants::line(&record), unlisted.or(unread))
    }

    /// `read` is the ledger's reading in a record of the stream whose first block is `first` (ONE-LEDGER), with the reason
    /// beside one that is null for this record's own cause. `answers` is whether the record answers an ask.
    fn read(&mut self, first: u64, answers: bool) -> (Option<LedgerRead>, Option<String>) {
        let standing = self.ledger.take().filter(|(of, _)| *of == first);
        let standing = standing.map(|(_, read)| read);
        let (read, unread) = match (standing, answers) {
            (Some(standing), false) => (standing, None),
            (None, false) => (None, None),
            (standing, true) => match (closed(&self.dir.join(LEDGER)), standing) {
                (Err(error), _) => (None, Some(format!("the ledger: {:?}", error.kind()))),
                (Ok(now), None) => (Some(now.into()), None),
                (Ok(now), Some(before)) => {
                    let same = before.filter(|before| *before == now.into());
                    let other = "the ledger reads otherwise than at an earlier ask of the stream";
                    let unread = same.is_none().then(|| other.to_owned());
                    (same, unread)
                }
            },
        };
        self.ledger = Some((first, read.clone()));
        (read, unread)
    }

    /// `publish` writes `line` under the name of the start's record of `kind`, with its syncs.
    fn publish(&self, kind: &str, line: &str) -> Result<(), String> {
        let name = record_name(kind, self.ordinal);
        state::publish(&self.dir, &name, line.as_bytes())
            .map_err(|error| format!("{name}: {:?}", error.kind()))
    }
}
