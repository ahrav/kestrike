//! A [`Refusal`] is immutable: it keeps the sentence and the [`Kind`] its constructor set. Only
//! [`Refusal::unfit`] sets the unfit mark, on a fault with an empty sentence. A fault also keeps
//! whether a reservation the allocator refused stands behind it ([`Refusal::found_no_room`]).

use std::collections::TryReserveError;
use std::fmt;
use std::io::{self, Write};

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
    unreserved: bool,
}

impl Refusal {
    /// A refusal of kind [`Kind::Refused`] holding `sentence`.
    pub fn refused(sentence: Text) -> Self {
        Self {
            sentence,
            kind: Kind::Refused,
            unfit: false,
            unreserved: false,
        }
    }

    /// A refusal of kind [`Kind::Fault`] holding `sentence`.
    pub fn fault(sentence: Text) -> Self {
        Self {
            sentence,
            kind: Kind::Fault,
            unfit: false,
            unreserved: false,
        }
    }

    /// Returns the fault for a reservation that fails during document reading or receipt text
    /// output, and for a failed reservation whose own sentence the allocator refused as well
    /// ([`Refusal::unreserved`]). Its sentence is empty, so making it asks nothing of the allocator.
    /// The six commands that print a refusal through a `refused` handler tell the fault by
    /// [`Refusal::is_unfit`] and write its line, which ends with `refused: `, as fixed text.
    pub fn unfit() -> Self {
        Self {
            sentence: Text::new(),
            kind: Kind::Fault,
            unfit: true,
            unreserved: true,
        }
    }

    /// The fault of a reservation the allocator refused, whose sentence says what found no room.
    /// `sentence` comes from a fallible builder, as `try_text!` is: where its bytes found room the
    /// fault holds them, and where the allocator refused them as well the fault is
    /// [`Refusal::unfit`]. So the words for a refused reservation never end the process. Either
    /// fault answers [`Refusal::found_no_room`].
    pub(crate) fn unreserved(sentence: Result<Text, TryReserveError>) -> Self {
        sentence.map_or_else(
            |_| Self::unfit(),
            |sentence| Self {
                unreserved: true,
                ..Self::fault(sentence)
            },
        )
    }

    /// Whether a reservation the allocator refused stands behind the refusal: it is a fault of
    /// [`Refusal::unreserved`], [`Refusal::unfit`] among them, or such a fault under another
    /// sentence ([`Refusal::fault_saying`]). A caller that words such a fault again keeps it a
    /// fault and asks the allocator for nothing it cannot do without.
    pub fn found_no_room(&self) -> bool {
        self.unreserved
    }

    /// A fault that holds `sentence` in the place of this refusal's own and answers
    /// [`Refusal::found_no_room`] as this refusal does.
    pub(crate) fn fault_saying(&self, sentence: Text) -> Self {
        Self {
            unreserved: self.unreserved,
            ..Self::fault(sentence)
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

    /// `line_to` writes the refusal line of `tool`, `<tool>: refused: <sentence>` and a line feed, to
    /// `err` and flushes it. It reserves the line fallibly and hands it to `err` by one `write_all`.
    /// Where the allocator refuses that reservation, it writes the same bytes in pieces, each by a
    /// `write_all` of its own, and asks nothing further of the allocator. A stream that takes every
    /// byte has taken the same bytes either way.
    ///
    /// # Errors
    ///
    /// The error of the first write that fails, or of the flush.
    pub(crate) fn line_to(&self, err: &mut dyn Write, tool: &str) -> io::Result<()> {
        match try_format(format_args!("{tool}: refused: {self}\n")) {
            Ok(line) => err.write_all(line.as_bytes())?,
            Err(_) => writeln!(err, "{tool}: refused: {self}")?,
        }
        err.flush()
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
