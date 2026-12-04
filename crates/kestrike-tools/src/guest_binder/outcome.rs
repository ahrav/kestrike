//! How a guest binder run ends: one of seven [`Outcome`]s, each with its exit and its words, reached by
//! the run's last step or by a [`Stop`] that a step returns. A [`RunFault`] instead leaves the run with
//! no outcome line.

use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::json;
use crate::text::Text;

/// The ends of a run in the order of their exits, from `Passed` at 0 to `Deadline` at 6.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The run qualified: [`crate::guest_binder::Record::judge`] found every condition of a pass.
    Passed,
    /// The guest exited and the record misses a condition of a pass.
    Failed,
    /// A step refused the run's inputs or a harness resource.
    Rejected,
    /// The console closed with no ready line, or the handshake deadline passed with no ready line on
    /// an open console.
    Handshake,
    /// The console closed with a ready line and no guest exit.
    Crashed,
    /// A signal ended the run.
    Interrupted,
    /// The console stayed open past the run deadline, or QEMU outlived its grace period after the
    /// console closed.
    Deadline,
}

/// Every outcome, each at the index of its exit.
pub const OUTCOMES: [Outcome; 7] = [
    Outcome::Passed,
    Outcome::Failed,
    Outcome::Rejected,
    Outcome::Handshake,
    Outcome::Crashed,
    Outcome::Interrupted,
    Outcome::Deadline,
];

impl Outcome {
    pub fn exit(self) -> u8 {
        self as u8
    }

    /// The words that open the run's outcome line and fill its record's `outcome`.
    pub fn words(self) -> &'static str {
        match self {
            Outcome::Passed => "qualified pass",
            Outcome::Failed => "case failed",
            Outcome::Rejected => "rejected input",
            Outcome::Handshake => "handshake missed",
            Outcome::Crashed => "ended without a result",
            Outcome::Interrupted => "interrupted",
            Outcome::Deadline => "run deadline",
        }
    }
}

/// A step's refusal: the run ends with `outcome`, and its outcome line writes `reason` behind the
/// outcome's words and a colon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stop {
    outcome: Outcome,
    reason: Text,
}

impl Stop {
    pub fn new(outcome: Outcome, reason: impl Into<Text>) -> Self {
        Self {
            outcome,
            reason: reason.into(),
        }
    }

    pub fn rejected(reason: impl Into<Text>) -> Self {
        Self::new(Outcome::Rejected, reason)
    }

    /// Use `resource` when the host denies the run a file, a directory or a read.
    pub fn resource(error: &impl fmt::Display) -> Self {
        Self::rejected(format!("the host refused a harness resource: {error}"))
    }

    pub fn outcome(&self) -> Outcome {
        self.outcome
    }

    pub fn reason(&self) -> &Text {
        &self.reason
    }
}

/// A step that leaves the run with no outcome to report.
#[derive(Debug)]
pub enum RunFault {
    /// The named stream of `<qemu> --version` holds bytes that are no UTF-8.
    VersionText(&'static str),
    /// The run failed to create, write or close `guest.json` at the given path.
    Record(PathBuf, io::Error),
    /// The reservation for the text of `guest.json` failed.
    Memory(json::Unfit),
}

impl fmt::Display for RunFault {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunFault::VersionText(stream) => {
                write!(out, "the {stream} of the version's capture is not UTF-8")
            }
            RunFault::Record(path, error) => write!(
                out,
                "the record {} cannot be written: {error}",
                Text::from_os(path.as_os_str())
            ),
            RunFault::Memory(unfit) => write!(out, "the record does not fit in memory: {unfit}"),
        }
    }
}

impl std::error::Error for RunFault {}

/// Why a step ended the run before its last step.
#[derive(Debug)]
pub enum Ended {
    Stopped(Stop),
    Fault(RunFault),
}

impl From<Stop> for Ended {
    fn from(stop: Stop) -> Self {
        Ended::Stopped(stop)
    }
}

impl From<RunFault> for Ended {
    fn from(fault: RunFault) -> Self {
        Ended::Fault(fault)
    }
}
