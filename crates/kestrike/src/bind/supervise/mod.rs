//! The shell of the owner's supervisor: a parent process that runs the supervisor core of one volume
//! (`host::supervise`), starts each incarnation of the volume's owner as its child, reads each child's end
//! through a process descriptor and restarts behind every end, after the core's backoff, until it is asked
//! to stop. The module is compiled for tests and under the lab cfg alone: no default build holds a
//! supervisor, since no default build holds an owner to supervise.
//!
//! - [`supervise`] is the loop (`shell`): the core's events and outputs, the record's lines, the stop.
//! - `child` is one child: its launch, the hook ahead of its exec, and the lines of its standard output.
//! - `record` is the two record files of the state directory, the supervisor's record and the open file,
//!   and the one table of the exit labels' words ([`LABELS`]).
//! - `reader` reads the record's newest start and newest end from its bytes ([`read`], [`newest`]).
//!
//! What the shell keeps of the direction's process rules: it constructs no gate; it numbers no incarnation
//! and decides no backoff, which are the core's; it persists nothing but the two record files, and reads
//! neither back into a start; it signals through a child's process descriptor alone and sends no `SIGKILL`.

mod child;
mod reader;
#[cfg(test)]
mod reader_tests;
mod record;
mod shell;
#[cfg(test)]
mod tests;

pub use reader::{Finished, Reading, Started, newest, read};
pub use record::{LABELS, OPEN_NAME, RECORD_NAME, Waited, word};
pub(crate) use record::{emptied_in_place, reset_files};
pub use shell::{
    Exited, Failed, POLICY, Program, RUN_BEHIND_US, START_US, Stopped, Supervision, supervise,
};
