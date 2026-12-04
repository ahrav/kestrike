//! [`run`] builds the hardware role named by the lane's `run` arguments and writes its receipt and
//! its `end` event.
//!
//! `run` prepares the role in this order: manifest validation, profile and role selection, the
//! platform row, `--controller`, the readiness wait, the role's environment file, the artifacts
//! directory, and the environment digest. `run` reopens the environment file to compute its digest.
//! If a preparation check rejects its input, `run` appends one `end` event with status 2, writes
//! `rejected input: <sentence>`, and returns 2. If the artifacts path resolves through a link loop,
//! `run` writes `hardware-lane: <message>` to standard error and returns 1.
//!
//! After preparing the role, `run` rejects an ignored SIGCHLD disposition, installs handlers that
//! record SIGTERM or SIGINT for the role, and marks descriptors already open above 2 close-on-exec.
//! It then checks the registry, opens the run directory, records the tree, the host's facts, the
//! platform check, the toolchain, the dependencies, the clean tree and the untracked files, and
//! builds. When those steps end, `run` appends an `end` event with the exit code and writes
//! `receipt.json` in the run directory if `run` opened one. If the build succeeds, `run` returns 1
//! and leaves the role uncredited. If `FactsError::handled` reports a host fact error as unhandled,
//! `run` writes `hardware-lane: <message>` to standard error and returns 1.
//!
//! `run` trusts the paths its arguments name and acts on them with its caller's authority: the
//! manifest, the environment file, the artifacts directory, the observer directory and the Cargo
//! program.

mod entry;
mod making;
mod options;

pub use entry::{FactSources, run};
