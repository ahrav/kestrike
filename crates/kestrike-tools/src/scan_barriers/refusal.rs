//! A [`Refusal`] holds the sentence a barrier rule gives for an input it rejects, and a [`Fault`] holds
//! the class of the exception Python raises past the rules' own refusals, with the tool's one-line
//! statement.

use std::fmt;

use crate::text::Text;

/// The sentence of an input the barrier rules reject.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal(Text);

impl Refusal {
    pub(crate) fn new(sentence: impl Into<Text>) -> Self {
        Self(sentence.into())
    }

    pub fn sentence(&self) -> &Text {
        &self.0
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Refusal {}

/// The class of a Python exception that a barrier rule stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    AttributeError,
    IndexError,
    KeyError,
    OverflowError,
    RecursionError,
    TypeError,
    ValueError,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Self::AttributeError => "AttributeError",
            Self::IndexError => "IndexError",
            Self::KeyError => "KeyError",
            Self::OverflowError => "OverflowError",
            Self::RecursionError => "RecursionError",
            Self::TypeError => "TypeError",
            Self::ValueError => "ValueError",
        }
    }
}

/// The Python exception class and the tool's one-line statement of an end the script reaches by a
/// traceback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    class: Class,
    statement: Text,
}

impl Fault {
    pub(crate) fn new(class: Class, statement: impl Into<Text>) -> Self {
        Self {
            class,
            statement: statement.into(),
        }
    }

    pub fn class(&self) -> Class {
        self.class
    }

    pub fn statement(&self) -> &Text {
        &self.statement
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.statement.fmt(f)
    }
}

impl std::error::Error for Fault {}

/// `Refused` ends a command with `refused: ` and the sentence and exit status 2; `Fault` ends it with
/// the statement and exit status 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Refused(Refusal),
    Fault(Fault),
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => refusal.fmt(f),
            Self::Fault(fault) => fault.fmt(f),
        }
    }
}

impl std::error::Error for End {}

impl From<Refusal> for End {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<Fault> for End {
    fn from(fault: Fault) -> Self {
        Self::Fault(fault)
    }
}
