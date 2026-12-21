//! The lab build's word `run`: one incarnation of an owner on one owner host, from its configuration and keys
//! to a serving tenure or to the incarnation's one exit, with each open's line on standard output and a
//! status that names the end.
//!
//! `run --config FILE --incarnation N --ended LABEL`, with `--status-fd D` behind them where a supervisor
//! starts the run, in this order:
//!
//! 1. The command line, the status descriptor it names, the configuration, the key file and every value of
//!    the start that has a constructor
//!    of its own (the wire's ports and client addresses, the storage's sizing, the arena's pools; the limits,
//!    the bounds and the periods are the loader's) are judged first. A refusal ends the run with status 2
//!    and the constructor's refusal beside the configuration keys it was built from, ahead of the owner
//!    lock, of the store and of the first device or port.
//! 2. The stop guard, the state directory's owner lock, the mappings, the verified assignment, the
//!    qualification and both lab gates, the storage and the file store's client follow. An end here is
//!    status 1.
//! 3. The dataplane comes up with the owner role's stage. The stage takes the bound claim of the mapped device
//!    entry ahead of every acquisition, and the claim of an entry read from the mappings file is refused, since
//!    the file's format holds no mark of the instance a bind bound: a run ends there on every host, with status
//!    1 and nothing of the dataplane acquired. Behind a claim that held the stage attaches the volume's
//!    controller with the medium withheld, and the start's body calls the incarnation function over the Linux
//!    platform, the disk, the
//!    dataplane's transport, the file store, the configured listing, the lab clock and the boot clock, with
//!    the incarnation `N` and the label `LABEL` of the volume's last end.
//! 4. A SIGTERM sets the stop flag: a bring-up, a tenure and a park end on it, stopped, through the teardown.
//!
//! What a run keeps:
//!
//! - The gates come from the lab constructors alone, over the qualification of the assignment that verified
//!   under the locked state directory's host key; a default build compiles none of this module.
//! - The library writes each open's line, once, to the handoff in front of standard output; the binary formats
//!   no open. A refused open's line stands ahead of the stop and of a park, so the journal of the process's
//!   standard output holds one line for each refused open.
//! - An exit that parks keeps the process until a stop request, a changed role or a failed role read, and runs
//!   no second recovery.
//! - A run that was given a status descriptor publishes through the incarnation function's link with the
//!   status period, and a relay on a thread of its own takes each status of the link's cell and writes it to
//!   that descriptor as one frame of the link codec, whole or not at all: the `Starting` status first, which
//!   the incarnation waits a status period at the most for the relay to take; then the tenure's statuses and
//!   a park's; and last the final status, where the incarnation returned one unpublished. A run with no
//!   status descriptor publishes to a cell that nothing takes from, and its tenure publishes no status.
//! - Behind a stop it cannot prove, of the controller or of the port, on a host with an IOMMU and on one
//!   without, the process does not end: it prints the cause once, keeps its custody, its arena and the owner
//!   lock, and waits to be contained. So no status of the table names an unproven stop, and no next start
//!   meets a controller this process may have left running.
//! - A store request that ends unknown or fails as unavailable ends the cycle: the tenure ends on the turn
//!   that reads it, the run ends with the cycle's status, and the next start follows a reset.
//! - The statuses stand in one table (`exits`), which the usage text prints.
//!
//! What this build leaves out: a link to a host agent (the statuses go to a supervisor's pipe alone, and the
//! link's inbox takes no message), the standby's wait (a waiting role
//! ends the run with its own status and no recovery), the retirement intake, a capture policy, and the mark of
//! the boot. No peer of a restart is bound, since the lookup of a standby's instance answers none. The two
//! record files of the state directory are the supervisor's (`supervise`), which takes each open's line from
//! this run's standard output.

mod exits;
mod hold;
mod lines;
mod stage;
mod start;
mod tenure;

pub(crate) use exits::exited;
#[cfg(test)]
pub(crate) use exits::{ENDS, LABELS};
pub(crate) use start::{Words, invoked};

#[cfg(test)]
#[path = "../run_tests.rs"]
mod tests;
