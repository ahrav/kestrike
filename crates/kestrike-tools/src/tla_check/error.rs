//! The TLC runner's case record, configuration readers and log readers return each failure as [`Error`].

use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::text::Text;

#[derive(Debug)]
pub enum Error {
    /// A refusal with its sentence: a case, a configuration or a log the rules do not read, a count or a
    /// coordinate of more than 4,300 digits that a log reader converts to an integer, a base file whose
    /// bytes are no UTF-8, or a base file's path that holds a NUL byte.
    Refused(Text),
    /// The read of `path` failed with `error`.
    Os { path: PathBuf, error: io::Error },
    /// A case of another shape than a rule reads, such as the kill basis of a case without a mutation.
    Type(Text),
    /// No prefix of the exit statuses opens the outcome.
    NoStatus(Text),
    /// A setting's name or an invariant outside `[A-Za-z_][A-Za-z0-9_]*`, at the step that writes it
    /// into a configuration's pattern or replacement template.
    Pattern(Text),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(sentence) | Self::Type(sentence) | Self::Pattern(sentence) => {
                sentence.fmt(f)
            }
            Self::Os { path, error } => write!(f, "{}: {error}", path.display()),
            Self::NoStatus(outcome) => {
                write!(f, "no exit status opens the outcome {}", outcome.repr())
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Os { error, .. } => std::error::Error::source(error),
            Self::Refused(_) | Self::Type(_) | Self::NoStatus(_) | Self::Pattern(_) => None,
        }
    }
}
