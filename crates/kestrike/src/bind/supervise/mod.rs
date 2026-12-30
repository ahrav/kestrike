//! The shell of the owner's supervisor: a parent process that runs the supervisor core of one volume
//! (`host::supervise`), starts each incarnation of the volume's owner as its child, reads each child's end
//! through a process descriptor and restarts behind every end, after the core's backoff, until it is asked
//! to stop or a child exits with a code its caller's table reads as the volume's last end. The module is
//! compiled for tests and under the lab cfg alone: no default build holds a supervisor, since no default
//! build holds an owner to supervise.
//!
//! - [`supervise`] is the loop (`shell`): the core's events and outputs, the record's lines, the stop.
//! - `child` is one child: its launch, the hook ahead of its exec, the lines of its standard output and the
//!   frames of its status pipe.
//! - [`frames`] is the status pipe between a child and its supervisor: one status of the link codec a frame,
//!   the two sides of the pipe and the relay of an owner's status cell.
//! - `record` is the record files of the state directory, the supervisor's record, the open file and the
//!   registrant file, and the one table of the exit labels' words ([`LABELS`]).
//! - `reader` reads from the record's bytes the newest start with its phase and its kept lines, and the
//!   newest end ([`read`], [`newest`]), and each child of the record in its order ([`runs`], [`recorded`]).
//! - `exercise` is what a lab exercise's commands do beside a running supervisor, in another process: the
//!   kill of the process that the record's newest child names, through a descriptor opened for its
//!   process ID and sent nothing unless the process's start tick and command line are the record's
//!   ([`kill`]), the note of it ([`killed`]), whether a recorded child runs ([`running`]) and the run of
//!   a bind command ([`ran`]).
//! - `witness` is the witness file of a lab nomination: the write of one witness for a standby's owner by a
//!   command beside it ([`witnessed`]), and that owner's take of it into its link's inbox ([`delivered`]).
//!
//! What the shell keeps to: it constructs no gate (the closed-gates rule of `gates_closed_tests`); it numbers
//! no incarnation and decides no backoff, which are the core's (CORE-DECIDES of `shell`); it persists
//! nothing but the record files, and reads none back into a start (`record`); it signals through a
//! child's process descriptor alone and sends no `SIGKILL` (DESCRIPTOR-ONLY of `shell`).
//!
//! What the calling process owes the shell, and what it does behind an error that leaves a child, which is
//! to end and to call no more, is the text of [`supervise`].

mod child;
mod exercise;
pub mod frames;
mod reader;
#[cfg(test)]
mod reader_tests;
mod record;
mod shell;
#[cfg(test)]
mod tests;
mod witness;
#[cfg(test)]
mod witness_tests;

pub use exercise::{KILL_NAME, Killed, Unkilled, kill, killed, ran, running};
pub use reader::{
    EndLabel, Finished, KEPT_LINES, Kept, Reading, Run, Started, Unlisted, newest, read, recorded,
    runs,
};
pub use record::{
    LABELS, OPEN_NAME, RECORD_NAME, REGISTRANT_NAME, TAKEOVERS, Waited, takeover_word, word,
};
pub(crate) use record::{emptied_in_place, reset_files};
pub use shell::{
    Exited, Failed, POLICY, Program, RUN_BEHIND_US, START_US, Stopped, Supervision, supervise,
};
pub use witness::{WITNESS_NAME, WITNESS_US, delivered, taken, witnessed};
