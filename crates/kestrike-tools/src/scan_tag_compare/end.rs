//! A refusal carries the site's diagnostic. A raised error keeps its class so the caller can decide whether the site or the command ends.

use crate::text::Text;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    ValueError,
    KeyError,
    IndexError,
    TypeError,
    StopIteration,
    AttributeError,
    OverflowError,
}

/// A refusal can quote or carry raw operand text, including a lone surrogate. A raised error has a library-authored statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Refused(Text),
    Raised { class: Class, statement: String },
}

impl End {
    pub(super) fn range() -> Self {
        Self::Refused("an integer outside the range the tool computes on".into())
    }
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(message) => fmt::Display::fmt(message, f),
            Self::Raised {
                statement: message, ..
            } => f.write_str(message),
        }
    }
}

impl std::error::Error for End {}
