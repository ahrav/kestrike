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
//! - LEDGER-AHEAD: in the same forms each record of a stream states the ledger as this thread read it directly ahead of
//!   the record that answers an ask. A record of the stream's end replaces that record under its name, so it repeats the
//!   last answer's reading: a reading at the end would take in lines acknowledged behind the preempt.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

use super::super::super::cell::exercise::{opening, record_name};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::owner::Opened;
use super::super::super::cell::state;
use super::super::instants::{self, recorded};
use super::super::reading::launched;
use super::form::Form;
use super::records::{ASK, Answer, Ask, Pending};
use super::store::{Closed, Listing, ledger, listed};

/// What the owner's thread hands the worker: a look for an ask whose number is above `answered`, or a record's line.
pub(super) enum Piece {
    Look { answered: u64 },
    Record { kind: &'static str, line: String },
}

/// What the worker gives back for a piece: the ask that a look found, or whether the record is confirmed. An error is
/// the text that the owner's thread tells, and so is the text beside a confirmed record: why the store's listing or the
/// ledger's reading in it is null.
pub(super) enum Done {
    Look(Result<Option<Ask>, String>),
    Record(Result<Option<String>, String>),
}

/// The owner's side. `pieces` is `None` once the exchange is closed, and `out` is set while an answer is owed.
pub(super) struct Exchange {
    pieces: Option<SyncSender<Piece>>,
    done: Receiver<Done>,
    out: bool,
}

impl Exchange {
    /// `free` is whether the worker owes no answer, so the next piece has its place.
    pub(super) fn free(&self) -> bool {
        !self.out
    }

    /// `hand` gives the worker `piece` where the exchange is [`free`](Self::free). One that finds the worker ended is
    /// dropped: the tenure's end reads that the worker ended early.
    pub(super) fn hand(&mut self, piece: Piece) {
        debug_assert!(self.free(), "a piece is out");
        self.out = (self.pieces.as_ref()).is_some_and(|pieces| pieces.try_send(piece).is_ok());
    }

    /// `taken` is the answer that the worker has ready, if any.
    pub(super) fn taken(&mut self) -> Option<Done> {
        if self.free() {
            return None;
        }
        let taken = self.done.try_recv();
        self.out = matches!(taken, Err(TryRecvError::Empty));
        taken.ok()
    }

    /// `awaited` waits for the answer that is owed. It is `None` where none is, and where the worker ended ahead of it.
    pub(super) fn awaited(&mut self) -> Option<Done> {
        let owed = std::mem::take(&mut self.out);
        owed.then(|| self.done.recv().ok()).flatten()
    }

    /// `close` lets the worker end behind the piece it has.
    pub(super) fn close(&mut self) {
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
/// stream's records state the store and the ledger ([`Form::made`]), and `closing` is the listing that the first record
/// of a stream's end stated, under the number of that stream's first block. `answered` is the ledger's reading in the
/// last record of a stream, under the same number.
pub(super) struct Worker {
    dir: PathBuf,
    base: Base,
    ordinal: u64,
    started: Option<String>,
    lists: bool,
    closing: Option<(u64, Listing)>,
    answered: Option<(u64, Option<Closed>)>,
    pieces: Receiver<Piece>,
    done: SyncSender<Done>,
    ahead: Option<Ahead>,
}

impl Worker {
    /// `new` is a worker over `dir` for the start `ordinal` of the form `form`, with the owner's side of its exchange. The
    /// tenure's entry makes it, and it reads the start's record here and at no later time.
    pub(super) fn new(dir: PathBuf, base: Base, (ordinal, form): (u64, Form)) -> (Exchange, Self) {
        let (pieces, handed) = sync_channel(1);
        let (answers, done) = sync_channel(1);
        let exchange = Exchange {
            pieces: Some(pieces),
            done,
            out: false,
        };
        let worker = Self {
            started: launched(&dir, ordinal),
            dir,
            base,
            ordinal,
            lists: form.made(),
            closing: None,
            answered: None,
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
    /// state them, and leaves every other record as it came. It lists the store directly ahead of the publication: for
    /// each record of a stream that runs, and for the first one of a stream's end, whose listing each later one of that
    /// end repeats. So the second listing is as near to the stream's end as this thread comes. It reads the ledger for
    /// each record of a stream that runs alone: a stream that ended ahead of any answer states null. A look for an ask
    /// waits behind both.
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
        if record.ended.is_some() {
            self.closing = Some((record.first, listing.clone()));
        }
        record.store_files = Some(listing);
        let (read, unread) = match self.answered.take() {
            Some((first, read)) if record.ended.is_some() && first == record.first => (read, None),
            _ if record.ended.is_some() => (None, None),
            _ => ledger(&self.dir),
        };
        self.answered = Some((record.first, read.clone()));
        record.ledger = Some(read);
        let untold = [
            unlisted.map(|why| format!("the listing of the store: {why}")),
            unread.map(|why| format!("the reading of the ledger: {why}")),
        ];
        let untold: Vec<String> = untold.into_iter().flatten().collect();
        let untold = (!untold.is_empty()).then(|| untold.join("; "));
        (instants::line(&record), untold)
    }

    /// `publish` writes `line` under the name of the start's record of `kind`, with its syncs.
    fn publish(&self, kind: &str, line: &str) -> Result<(), String> {
        let name = record_name(kind, self.ordinal);
        state::publish(&self.dir, &name, line.as_bytes())
            .map_err(|error| format!("{name}: {:?}", error.kind()))
    }
}
