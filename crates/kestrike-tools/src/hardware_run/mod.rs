//! [`run`] builds the hardware role named by the lane's `run` arguments, writes its receipt and,
//! when `--observer` names a directory, attempts to append its `end` event.
//!
//! `run` prepares the role in this order: manifest validation, profile and role selection, the
//! platform row, `--controller`, the readiness wait, the role's environment file with the role's
//! environment over the process's, the artifacts directory, and the environment digest. `run`
//! reopens the environment file to compute its digest. If a preparation check rejects its input,
//! `run` attempts one `end` event with status 2, ignores a failed append, writes
//! `rejected input: <sentence>`, and returns 2.
//!
//! After preparing the role, `run` rejects an ignored SIGCHLD disposition, installs handlers that
//! record SIGTERM or SIGINT for the role, and marks descriptors already open above 2 close-on-exec.
//! It then checks the registry, opens the run directory, records the tree, the host's facts, the
//! platform check, the toolchain, the dependencies, the clean tree and the untracked files, and
//! builds. After those steps, `run` reads the signal record. A recorded signal sets the status to
//! 5. `run` attempts an `end` event with the resulting status. An append failure and a signal first
//! recorded after that read leave an uncredited status unchanged. `run` then writes `receipt.json`
//! in the run directory if `run` opened one. If the save fails, `run` returns 2, and an appended
//! event keeps the earlier status. If the build succeeds and the record holds no signal, `run`
//! returns 1 and leaves the role uncredited.
//!
//! In two cases, `run` writes one line `hardware-lane: <message>` to standard error and returns 1
//! before attempting an `end` event or writing `receipt.json`: artifacts path resolution fails with
//! an unnumbered system error, such as a link loop or links nested past [`crate::paths::DEPTH`]; or
//! `FactsError::handled` reports a host fact error as unhandled, in which case the run directory
//! retains its run record.
//!
//! `run` trusts the paths its arguments name and acts on them with its caller's authority: the
//! manifest, the environment file, the artifacts directory, the observer directory and the Cargo
//! program.

mod entry;
mod making;
mod options;

pub use entry::{FactSources, Made, run};
