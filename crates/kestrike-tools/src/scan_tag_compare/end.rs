//! A refusal carries the site's diagnostic. A raised error keeps its class so the caller can decide whether the site or the command ends.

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Refused(String),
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
            Self::Refused(message)
            | Self::Raised {
                statement: message, ..
            } => f.write_str(message),
        }
    }
}

impl std::error::Error for End {}
