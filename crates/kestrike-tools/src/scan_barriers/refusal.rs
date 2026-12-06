//! A [`Refusal`] holds the sentence a barrier rule gives for an input it rejects, and a [`Fault`] holds
//! the tool's one-line statement. A caller prefixes a refusal's sentence with `refused: ` and exits with
//! status 2, and prints a fault's statement and exits with status 1.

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault(Text);

impl Fault {
    pub(crate) fn new(statement: impl Into<Text>) -> Self {
        Self(statement.into())
    }

    pub fn statement(&self) -> &Text {
        &self.0
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Fault {}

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
