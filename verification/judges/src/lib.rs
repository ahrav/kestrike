#![doc = include_str!("../README.md")]

pub mod lanes;
pub mod ledger;
pub mod phase;
pub mod receipt;
pub mod verdict;
pub mod words;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Credited,
    Mismatch,
    ToolFailure,
    Incomplete,
}

impl Outcome {
    pub fn code(self) -> i32 {
        match self {
            Outcome::Credited => 0,
            Outcome::Mismatch => 1,
            Outcome::ToolFailure => 2,
            Outcome::Incomplete => 3,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Outcome::Credited => "credited",
            Outcome::Mismatch => "mismatch",
            Outcome::ToolFailure => "tool-failure",
            Outcome::Incomplete => "incomplete",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub outcome: Outcome,
    pub detail: String,
}

impl Verdict {
    pub fn new(outcome: Outcome, detail: impl Into<String>) -> Self {
        Verdict {
            outcome,
            detail: detail.into(),
        }
    }
}

pub fn refuse(detail: impl Into<String>) -> Verdict {
    Verdict::new(Outcome::ToolFailure, detail)
}

pub type Judged<T> = Result<T, Verdict>;

#[cfg(test)]
#[path = "lib_tests.rs"]
pub(crate) mod tests;
