//! A [`Refusal`] is immutable: it keeps the sentence and the [`Kind`] its constructor set. Only
//! [`Refusal::unfit`] sets the unfit mark, on a fault with an empty sentence.

use std::collections::TryReserveError;
use std::fmt;
use std::io::Write;

use crate::json::Unfit;
use crate::text::{Text, try_format};

/// The outcome a refusal covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An input that a rule refuses. The readers' refusals are examples: a path that does not open, a
    /// file of another kind, over its limit or growing during the read, invalid JSON, and every
    /// manifest check refusal, including a report that the check cannot read a value's kind.
    Refused,
    /// A failure outside the gate's rules. The readers' faults are examples: a failed status, read or
    /// close of an opened file, a manifest check error without a sentence, a catalog of another shape,
    /// or a lookup of an array or an object among the obligation ids. [`Refusal::unfit`] makes the
    /// marked fault of a failed reservation.
    Fault,
}

/// `Refusal` states why the gate does not take an input. The caller decides what to write and which exit
/// status to return.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    sentence: Text,
    kind: Kind,
    unfit: bool,
}

impl Refusal {
    /// A refusal of kind [`Kind::Refused`] holding `sentence`.
    pub fn refused(sentence: Text) -> Self {
        Self {
            sentence,
            kind: Kind::Refused,
            unfit: false,
        }
    }

    /// A refusal of kind [`Kind::Fault`] holding `sentence`.
    pub fn fault(sentence: Text) -> Self {
        Self {
            sentence,
            kind: Kind::Fault,
            unfit: false,
        }
    }

    /// Keeps the fault's diagnostic when its text fits, and the mark otherwise.
    pub(crate) fn fault_or_unfit(sentence: Result<Text, TryReserveError>) -> Self {
        sentence.map_or_else(Self::from, Self::fault)
    }

    /// Returns the marked fault for a failed reservation with no diagnostic text. The six
    /// commands write its line, which ends with `refused: `, as fixed text.
    pub fn unfit() -> Self {
        Self {
            sentence: Text::new(),
            kind: Kind::Fault,
            unfit: true,
        }
    }

    /// Whether [`Refusal::unfit`] made the refusal.
    pub fn is_unfit(&self) -> bool {
        self.unfit
    }

    pub fn sentence(&self) -> &Text {
        &self.sentence
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Writes and flushes the command's refusal, returning 2 on success or 120 on either error.
    /// `blank` is its fixed line for the mark, including the final line feed. If the formatted
    /// line does not fit, the stream receives the same words in pieces.
    pub(crate) fn report(&self, err: &mut dyn Write, blank: &'static str) -> u8 {
        let wrote = if self.is_unfit() {
            err.write_all(blank.as_bytes())
        } else {
            let prefix = blank.strip_suffix('\n').expect("a refusal line ends in LF");
            let words = format_args!("{prefix}{self}\n");
            match try_format(words) {
                Ok(line) => err.write_all(line.as_bytes()),
                Err(_) => err.write_fmt(words),
            }
        };
        wrote.and_then(|()| err.flush()).map_or(120, |()| 2)
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.sentence.fmt(f)
    }
}

impl std::error::Error for Refusal {}

impl From<TryReserveError> for Refusal {
    fn from(_: TryReserveError) -> Self {
        Self::unfit()
    }
}

impl From<Unfit> for Refusal {
    fn from(_: Unfit) -> Self {
        Self::unfit()
    }
}
