//! [`run`] builds the hardware role named by the lane's `run` arguments and writes its receipt and
//! its `end` event.
//!
//! `run` prepares the role in this order: manifest validation, profile and role selection, the
//! platform row, `--controller`, [`readiness_wait`], [`role_environment`], the artifacts directory,
//! and [`environment_digest`], which reopens the environment file to compute its digest. If
//! preparation fails, `run` appends one `end` event with status 2, writes
//! `rejected input: <sentence>`, and returns 2.
//!
//! After preparing the role, `run` rejects an ignored SIGCHLD disposition, installs handlers that
//! record SIGTERM or SIGINT for the role, and marks descriptors already open above 2 close-on-exec.
//! It then checks the registry, opens the run directory, records the tree, the host's facts, the
//! platform check, the toolchain, the dependencies, the clean tree and the untracked files, and
//! builds. After opening the run directory, `run` appends an `end` event with the exit code and
//! writes `receipt.json` there. If the build succeeds, `run` returns 1 and leaves the role
//! uncredited.
//!
//! `run` trusts the paths its arguments name and acts on them with its caller's authority: the
//! manifest, the environment file, the artifacts directory, the observer directory and the Cargo
//! program.

mod entry;
mod making;
mod options;

pub use entry::{FactSources, run};
pub use making::{
    OBSERVER_OPERATIONS, Supplied, environment_digest, readiness_wait, role_environment,
};
