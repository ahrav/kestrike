//! Each run uses a directory under the caller's artifacts directory, in which the probes of
//! the tree and the toolchain, `cargo metadata` and the build of the target's test executable run as
//! supervised children, and `artifact.json` holds the record. [`Run::new`] makes a run of the library
//! target at the dev profile, [`Run::reproducing`] a run of the caller's target and profile, and
//! [`finish()`] ends either with its code and verdict.
//!
//! Each child leads its own session and writes stdout and stderr to separate files in the run directory.
//! The run opens those files, and its record, without a wait and as regular files under their own
//! names (`output` of `supervise.rs`): a FIFO, a link and any other entry that is no regular file
//! at such a name is refused. It reads the outputs it judges through the crate's opener, without
//! a wait and as regular files alone, and within a bound (`read` of `run.rs`): `OUTPUT_BYTES` of
//! a probe's output, the metadata step's, the build's and an attempt's, and [`LISTING_BYTES`] of a
//! listing. A longer output is the step's fault, and no part of it is decoded.
//! [`supervise()`] checks the caller's
//! [`Interrupt`](crate::process::Interrupt) after it holds the child and on each wait iteration. If
//! `Interrupt` holds a signal, including one recorded before the call, `supervise` stops the child's
//! process group and returns a refusal with code [`INTERRUPTED`]. Every step that starts a child
//! requires the caller to be the child's sole waiter and to use either the default SIGCHLD disposition
//! or a SIGCHLD handler, with `SA_NOCLDWAIT` clear in either case.
//!
//! [`Run::save`] writes the record in Python's `json.dumps(record, indent=2, sort_keys=True)` format,
//! followed by a line feed, to `artifact.json` in place.
//!
//! The caller trusts the artifacts directory, the Cargo program and every directory a step names; the
//! module creates and writes entries there with the caller's authority.

mod attempt;
mod build;
mod command;
mod finish;
mod metadata;
mod run;
mod select;
mod supervise;

use std::fmt;

pub use self::attempt::attempt;
#[cfg(test)]
pub(crate) use self::attempt::summaries;
pub use self::build::build;
pub use self::command::{Process, TOOL, reproduce, run};
pub use self::finish::{STREAM_FAILED, finish};
pub use self::metadata::{Package, metadata};
pub(crate) use self::run::OUTPUT_BYTES;
pub use self::run::{
    Host, LIBRARY_TEST_LTO, LIBRARY_TEST_UNITS, Reproduction, Request, Run, probe, release_settings,
};
pub(crate) use self::select::LISTING_BYTES;
pub use self::select::select;
pub use self::supervise::{Supervised, supervise};
pub(crate) use self::supervise::{start_leader_on, start_with_files, supervised, truncated};
pub use crate::red_green::runner::{
    BUILD_FAILURE, CRASH, INTERRUPTED, REJECTED, REPRODUCED, WATCHDOG,
};
use crate::text::{Text, text};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Refused {
        code: i32,
        reason: Text,
    },
    /// `Fault` names the failed step, the path it read or wrote and the error. A caller that ends the run
    /// on a fault ends it as a rejected input.
    Fault(Text),
}

impl Stop {
    fn refused(code: i32, reason: Text) -> Self {
        Self::Refused { code, reason }
    }

    fn interrupted(signal: i32) -> Self {
        Self::refused(INTERRUPTED, text!("interrupted by signal ", signal))
    }
}

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused { reason, .. } | Self::Fault(reason) => reason.fmt(f),
        }
    }
}

impl std::error::Error for Stop {}
