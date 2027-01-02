//! The worker of a gated tenure reads a command's ask and publishes the record that answers it, on a thread of its
//! own, so a slow read or sync of the state directory holds up no turn of the owner.
//!
//! Invariants:
//!
//! - TURN-NEVER-WAITS: the serving turn hands the worker a [`Piece`] and takes what became of it, each by one try on
//!   a channel of one place. A full channel and an empty one are answers, and the turn goes on.
//! - ONE-PIECE-OUT: the turn hands no piece while an earlier one has no outcome that it took. So the records reach
//!   their one name in the order of their turns, and the worker finds room for each outcome.
//! - TEXT-OF-ONE-TURN: a record comes to the worker as its whole text, which the turn took. The worker reads nothing
//!   of the tenure, and of the state directory the standing ask alone.

use std::io;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};

use super::instants::Ask;

/// What the serving turn hands the worker.
pub(super) enum Piece {
    /// A look for the standing ask.
    Look,
    /// The text of the record that answers an ask.
    Answer(String),
    /// The text of the record of a hold that parks no thread. The worker reads the standing ask ahead of its write.
    Hold(String),
}

/// What became of a piece.
pub(super) enum Done {
    /// The standing ask as a look read it. The refusal of that read is also the outcome of a hold's record whose
    /// standing ask does not read, and nothing of that record is written.
    Looked(Result<Option<Ask>, String>),
    Answered(io::Result<()>),
    /// The publication of a hold's record, and the number of the ask that stood ahead of it: 0 where none did.
    Held(io::Result<()>, u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Out {
    Look,
    Record,
}

/// The serving turn's end of the exchange. Its drop ends the worker behind the piece that the worker has.
pub(super) struct Exchange {
    pieces: SyncSender<Piece>,
    outcomes: Receiver<Done>,
    /// The piece whose outcome the turn has not taken.
    out: Option<Out>,
}

impl Exchange {
    /// `with` returns the turn's end beside the worker's body, which runs until that end drops. `read` reads the
    /// standing ask, and `publish` writes a record's text at the record's name.
    pub(super) fn with(
        read: impl Fn() -> Result<Option<Ask>, String> + Send,
        publish: impl Fn(&[u8]) -> io::Result<()> + Send,
    ) -> (Self, impl FnOnce() + Send) {
        let (pieces, handed) = mpsc::sync_channel(1);
        let (made, outcomes) = mpsc::sync_channel(1);
        let worker = move || {
            for piece in handed {
                let done = match piece {
                    Piece::Look => Done::Looked(read()),
                    Piece::Answer(text) => Done::Answered(publish(text.as_bytes())),
                    Piece::Hold(text) => match read() {
                        Err(why) => Done::Looked(Err(why)),
                        Ok(ask) => {
                            let standing = ask.map_or(0, |ask| ask.ask);
                            Done::Held(publish(text.as_bytes()), standing)
                        }
                    },
                };
                if made.send(done).is_err() {
                    break;
                }
            }
        };
        let exchange = Self {
            pieces,
            outcomes,
            out: None,
        };
        (exchange, worker)
    }

    /// Whether the turn has the outcome of every piece that it handed.
    pub(super) fn idle(&self) -> bool {
        self.out.is_none()
    }

    /// Whether the worker has a record whose outcome the turn has not taken.
    pub(super) fn recording(&self) -> bool {
        self.out == Some(Out::Record)
    }

    /// `hand` hands `piece` over and returns whether the exchange took it. It takes none while a piece is out, and
    /// none where the worker ended or never started.
    pub(super) fn hand(&mut self, piece: Piece) -> bool {
        let out = match piece {
            Piece::Look => Out::Look,
            Piece::Answer(_) | Piece::Hold(_) => Out::Record,
        };
        let handed = self.idle() && self.pieces.try_send(piece).is_ok();
        if handed {
            self.out = Some(out);
        }
        handed
    }

    /// `take` returns the outcome of the piece that is out, and `None` while it has none. A worker that ended with
    /// the piece leaves unknown what it wrote, which reads as a publication that failed.
    pub(super) fn take(&mut self) -> Option<Done> {
        let done = match self.outcomes.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                Done::Answered(Err(io::ErrorKind::BrokenPipe.into()))
            }
        };
        self.out.take().map(|_| done)
    }

    /// `end` ends the worker and waits for it: a piece that it has is done first, for as long as the state directory
    /// holds it. It returns the outcome that no turn took.
    pub(super) fn end(self) -> Option<Done> {
        drop(self.pieces);
        self.outcomes.iter().last()
    }
}
