//! The lab build's word `run`: one incarnation of an owner on one owner host, from its configuration and keys
//! to a serving tenure or to the incarnation's one exit, with each open's line on standard output and a
//! status that names the end.
//!
//! `run --config FILE --incarnation N --ended LABEL`, in this order:
//!
//! 1. The command line, the configuration, the key file and every value of the start that has a constructor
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
//!    the incarnation `N` and the label `LABEL` of the volume's last end, and with the link whose inbox the
//!    start's producer feeds from standard input (`nominations`).
//! 4. A SIGTERM sets the stop flag: a standby's wait, a bring-up, a tenure and a park end on it, stopped, a
//!    tenure and a bring-up through the teardown.
//!
//! What a run keeps:
//!
//! - The gates come from the lab constructors alone, over the qualification of the assignment that verified
//!   under the locked state directory's host key; a default build compiles none of this module.
//! - The library writes each open's line, once, to the handoff in front of standard output; the binary formats
//!   no open. A refused open's line stands ahead of the stop and of a park, so the journal of the process's
//!   standard output holds one line for each refused open.
//! - An exit that parks keeps the process until a stop request, a changed role or a failed role read, and runs
//!   no second recovery. A park with no served tenure publishes nothing: no status link stands in this build.
//! - A host the records name standby waits inside the incarnation function, and the controller the stage
//!   attached stays as the bring-up left it through that wait: attached, its medium withheld, with no command
//!   sent on it. A nomination of the record's `(g, owner, E)` that the link's inbox holds starts one takeover:
//!   its compare-and-swap is acknowledged first, its connect then installs the state directory's record on
//!   that one attachment (`install_restart`), and the takeover fences and serves at `E + 1` in this process.
//!   The vetting step is a restart's and a fresh acquisition's and does not run for a takeover; `tenure`
//!   names the checks that stand on the takeover's road in its place. A takeover whose install is refused
//!   ends as a rerun, with the driver handed back to the stop and no retry at that tenure. A wait that ends
//!   with no takeover installs nothing and returns the transport with no stop of the incarnation, and the
//!   release then stops and detaches the controller no connect took. Three ends are told apart: a named
//!   standby's wait, which runs here; an unnamed role, which returns with no wait run and ends the run with
//!   status 7; and a park, which follows an exit and the proven stop of what the incarnation left.
//! - The link's nominations come from standard input, as whole Nominate frames of the link codec, read on a
//!   thread of the start: this process holds no agent, so its starter stands for the agent's side of the
//!   link. A terminal is never read. An end of input or a frame that is no whole nomination ends the
//!   producer with one line on standard error, after which the wait goes on and takes no nomination. The
//!   producer ends with the tenure and is joined where its loop ended within its bound; a thread still
//!   inside its read is kept on the process's list and never detached.
//! - Behind a stop it cannot prove, of the controller or of the port, on a host with an IOMMU and on one
//!   without, the process does not end: it prints the cause once, keeps its custody, its arena and the owner
//!   lock, and waits to be contained. So no status of the table names an unproven stop, and no next start
//!   meets a controller this process may have left running.
//! - A store request that ends unknown or fails as unavailable ends the cycle: the tenure ends on the turn
//!   that reads it, the run ends with the cycle's status, and the next start follows a reset.
//! - The statuses stand in one table (`exits`), which the usage text prints.
//!
//! What this build leaves out: the status link and the two record files, an agent and its detector (the
//! wait's window is the composition's own value, and no nomination is minted here), the unnamed role's wait
//! (that role ends the run with its own status and no recovery), the retirement intake, a capture policy, and
//! the mark of the boot. No peer of a restart or of a takeover is bound, since the lookup of a peer's
//! instance answers none.

mod exits;
mod hold;
mod lines;
mod nominations;
mod stage;
mod start;
mod tenure;

pub(crate) use start::invoked;

#[cfg(test)]
#[path = "../run_tests.rs"]
mod tests;
