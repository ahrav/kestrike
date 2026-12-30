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

    /// Returns the fault of a reservation of memory that fails, such as one for a document's parse,
    /// for a file's bytes, for a list of a judgment or for a receipt's text. Its sentence is empty,
    /// since a sentence would ask the allocator that has just refused. The six commands that print a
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

    /// The refusal as it came where [`Refusal::unfit`] made it, and `worded(self)` for every other
    /// refusal. A caller that puts a refusal's sentence into a sentence of its own goes through
    /// `reworded`: the marked fault keeps its mark, and its caller asks nothing of the allocator that
    /// has just refused, since `worded` does not run for it.
    pub fn reworded(self, worded: impl FnOnce(Self) -> Self) -> Self {
        if self.unfit { self } else { worded(self) }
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

#[cfg(test)]
#[path = "refusal_tests.rs"]
mod tests;
