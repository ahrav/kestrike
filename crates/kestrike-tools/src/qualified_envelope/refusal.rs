//! The envelope writer returns either the sentence of the first failed check, which a caller prints,
//! or a fault, where an input prevents the writer from evaluating a check.

use std::fmt;

use crate::text::Text;

use super::fault::Fault;

/// [`envelope`](super::envelope) returns `Sentence` for the first failed check in the writer's order,
/// and `Fault` for the check at which an input prevents evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Sentence(Text),
    Fault(WriterFault),
}

/// Identifies the input that prevents the writer from evaluating a check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriterFault {
    /// A gap rule's fault, the inventory's among them.
    Gap(Fault),
    /// The install record or the bindings file at `path` holds bytes that are invalid UTF-8.
    Undecoded { path: Text },
    /// A NUL or a surrogate outside U+DC80 to U+DCFF makes `path` invalid as a file system path.
    Unencodable { path: Text },
    /// The reader lacks the memory to buffer the file at `path` or to hold the JSON value it parses
    /// from the file.
    Exhausted { path: Text },
    /// A status lookup of `path` failed with an error other than `ENOENT`, `ENOTDIR`, `EBADF` and
    /// `ELOOP`.
    Unchecked { path: Text, error: String },
    /// The resolution of the install record's path failed.
    Unresolved { path: Text, error: String },
    /// The artifact reference at `path` is JSON of the Python type `found`, where a record is required.
    Reference { path: Text, found: &'static str },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sentence(sentence) => sentence.fmt(f),
            Self::Fault(fault) => fault.fmt(f),
        }
    }
}

impl fmt::Display for WriterFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gap(fault) => fault.fmt(f),
            Self::Undecoded { path } => write!(f, "{path} holds bytes that are no UTF-8"),
            Self::Unencodable { path } => write!(
                f,
                "the path {} holds a code point the file system cannot encode",
                path.repr()
            ),
            Self::Exhausted { path } => {
                write!(
                    f,
                    "the bytes of {path} exceed the memory the reader can allocate"
                )
            }
            Self::Unchecked { path, error } => write!(f, "the status of {path} is unread: {error}"),
            Self::Unresolved { path, error } => {
                write!(f, "the resolution of {path} fails: {error}")
            }
            Self::Reference { path, found } => write!(
                f,
                "the artifact reference {path} holds {found}, where a record is required"
            ),
        }
    }
}

impl std::error::Error for Refusal {}

impl std::error::Error for WriterFault {}

impl From<Fault> for Refusal {
    fn from(fault: Fault) -> Self {
        Self::Fault(WriterFault::Gap(fault))
    }
}

impl From<WriterFault> for Refusal {
    fn from(fault: WriterFault) -> Self {
        Self::Fault(fault)
    }
}
