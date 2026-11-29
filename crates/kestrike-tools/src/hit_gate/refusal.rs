//! The gate's refusal. Its [`Kind`] says who words its sentence: the gate's rules, or the library where
//! those rules word none.

use std::fmt;

use crate::text::Text;

/// Who words a refusal's sentence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A sentence of the gate's rules: a path that does not open, a file of another kind, over its limit
    /// or grown while it was read, bytes that are no JSON, or the manifest check's own refusal.
    Refused,
    /// The library's sentence for an outcome the gate's rules word no sentence for: a failed status, read
    /// or close of an opened file, a manifest check error without a sentence, a catalog of another shape,
    /// or a lookup of an array or an object among the obligation ids.
    Fault,
}

/// `Refusal` states why the gate does not take an input. The caller decides what to write and which exit
/// status to return.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    sentence: Text,
    kind: Kind,
}

impl Refusal {
    /// A refusal of kind [`Kind::Refused`] holding `sentence`.
    pub fn refused(sentence: Text) -> Self {
        Self {
            sentence,
            kind: Kind::Refused,
        }
    }

    /// A refusal of kind [`Kind::Fault`] holding `sentence`.
    pub fn fault(sentence: Text) -> Self {
        Self {
            sentence,
            kind: Kind::Fault,
        }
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
