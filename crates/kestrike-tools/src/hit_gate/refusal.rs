//! A [`Refusal`] is immutable: it keeps the sentence and the [`Kind`] its constructor set. Only
//! [`Refusal::unfit`] sets the unfit mark, on a fault with an empty sentence.

use std::fmt;

use crate::json::Unfit;
use crate::text::Text;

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

    /// Returns the fault for a reservation that fails, whether the allocator refuses it or its size
    /// passes what a reservation can ask: of a file's bytes, of a
    /// document's or a receipt's text, of a list a judge fills, or of a child's output. Its sentence
    /// is empty, since a sentence would ask the allocator again. The six commands that print a
    /// refusal through a `refused` handler tell the fault by [`Refusal::is_unfit`] and write its
    /// line, which ends with `refused: `, as fixed text.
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
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.sentence.fmt(f)
    }
}

impl std::error::Error for Refusal {}

impl From<Unfit> for Refusal {
    fn from(_: Unfit) -> Self {
        Self::unfit()
    }
}
