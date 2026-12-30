//! The lab build's word `run`: one incarnation of an owner on one owner host, from its configuration and keys
//! to a serving tenure or to the incarnation's one exit, with each open's line on standard output and a
//! status that names the end.
//!
//! `run --config FILE --incarnation N --ended LABEL --takeover STATE`, with `--status-fd D` behind them where a
//! supervisor starts the run, in this order:
//!
//! 1. The command line is read: `N` is the incarnation its starter assigns the run, and `LABEL` the label of
//!    the volume's last end, or `none`. Another form ends the run with status 2 and the usage text. `D` is
//!    the number under which a supervisor left the write end of its status pipe open for the run: the run
//!    takes a descriptor of its own on that end, and a `D` that names no such end ends the run with status 2
//!    and one line that says so, ahead of the configuration.
//! 2. The configuration at `FILE` is loaded and its places are admitted, as for `init` and `reset`
//!    (`lab_provision`): its state directory is private to its user, and neither the configuration nor the key
//!    file stands under a name that a record write, the owner lock's sweep or the mark of the boot takes. Then
//!    the key file its `keys` line names is loaded, for that configuration's own clients and PUT grant, and
//!    then every value of the start that has a constructor of its own is built from the configuration
//!    (`Plan::of`: the wire's ports and client addresses, the storage's sizing, the arena's pools, the capture
//!    policy), with the storage and the endpoint's caps the plan gives over it. The plan's layout is the
//!    one the store's record of the volume holds: ahead of the plan the run opens the table the
//!    configuration names (`table::opened`) and sends it one read of that record (`lab_layout`), which
//!    writes nothing, takes no lock and makes no store client and no watermark. A refusal of the
//!    configuration, of the key file, of the plan or of the caps ends the run with status 2 and the refusal,
//!    and so does a table that holds no record of the volume, with one line that names the word that seeds
//!    one: the layout is a value the start is planned from. A sample of the thread's CPUs that fails, ahead
//!    of the plan, a table that does not open or answer and a storage the host does not initialize end it
//!    with status 1 and one line. Each stands ahead of the owner lock, of
//!    the first device or port and of the store's first write.
//!    `time_namespace::check` runs after `Plan::of` and before `plan.storage`.
//! 3. Startup sets up both stream handoffs, installs the stop guard, and acquires the state directory's owner
//!    lock. The stop guard remains active until the run's last line drains. Failure to acquire the owner lock
//!    ends the run with status 1.
//! 4. Under the lock it reads the mark of the boot, at its name and at each name a removal set it aside to.
//! 5. The verified assignment, the qualification and both lab gates and the store session's client follow,
//!    the client over the table the plan read, under the watermark log of the state directory (`lab_store`).
//!    An end here is status 1.
//! 6. The dataplane comes up with the owner role's stage. The stage takes the bound claim of the mapped device
//!    entry ahead of every acquisition. The claim requires the mark of the instance that the entry's bind
//!    recorded, which a mappings record of format 5 holds: over an entry of format 4, which holds none, a
//!    run that reaches the claim, behind the bring-up's own check of its inventory, ends there with status
//!    1 and nothing of the dataplane acquired. Behind a claim that held the stage attaches the volume's
//!    controller with the medium withheld, and the start's body calls the incarnation function over the
//!    Linux platform, the disk, the dataplane's transport, the store session's client, the configured
//!    listing, the lab clock and the boot clock, with the incarnation `N` and the label `LABEL` of the
//!    volume's last end.
//! 7. A SIGTERM sets the stop flag. A tenure ends on it stopped, through its teardown, and a park ends on it
//!    stopped: status 0. A bring-up ends on it held, status 4: the library withdraws a bring-up's storage on
//!    a stop request, and a withdrawn bring-up ends held and is settled through its fallback.
//! 8. Behind an end that left no device in reach of memory the mark the start laid is lifted, or the run's
//!    last line names the lift's refusal, both handoffs are drained, and the status names the end.
//!
//! What a run keeps:
//!
//! - The gates come from the lab constructors alone, over the qualification of the assignment that verified
//!   under the locked state directory's host key; a default build compiles none of this module.
//! - The admission of its places holds the state directory, and the file store's directory where an
//!   earlier build left one, by a descriptor each and reads no entry of it. The store is the table the
//!   configuration names, the one two owner hosts read, and the run opens it once, ahead of the plan. The
//!   open of the store session's client (`lab_store`), behind the gates, sweeps the watermark log's staging
//!   entries and loads the watermark itself, and sends the store no request: these stand ahead of the
//!   client and of its tally, on a start that reaches no incarnation as well, and one that fails ends the
//!   start short, with status 1. The open records no watermark, so a state directory with no watermark log
//!   is refused there: a reset alone records one. Every record the incarnation reads or writes goes
//!   through that one client.
//! - The dataplane's values and the endpoint's caps come from the judged plan, each by one call, and the
//!   serving values from the plan as well. Nothing of them is read from the configuration a second time.
//! - The library writes each open's line, once, to the handoff in front of standard output; the binary formats
//!   no open. A refused open's line stands ahead of the stop, and the run's end drains the handoff, so the
//!   journal of the process's standard output holds one line for each open.
//! - A host the records name standby, or name in no role, waits: the incarnation function runs its standby
//!   arm (STANDBY-WAITS of the tenure's file). At the wait's first view period, ahead of its first role
//!   read, the run stops the controller that its stage attached to its proven stop, so a waiting role
//!   holds no disk handle; it holds its port and, on a host with no IOMMU, the mark of the boot. The wait
//!   enrolls the host's pair once the records show its attach, takes a lab witness from the state
//!   directory into its nominations, and ends on a stop request, on a change of its role, or behind a
//!   takeover's committed write: the connect of that takeover finds no handle and refuses, the run ends
//!   as a rerun, and the next start runs the same-host restart over the record that names this host owner.
//! - A mark of the running boot is lifted by a proven stop of this process alone, and a mark of another boot
//!   by the admission that reads it stale. The run reads no option, no environment word and no operator's
//!   word for a mark.
//! - Behind a start or a stop that leaves a device in reach of memory, of the controller or of the port, and
//!   behind a bring-up or an incarnation that unwinds, on a host with an IOMMU and on one without, the
//!   process does not end: it prints the cause once, keeps its custody, the owner lock and the arena where
//!   the release left it mapped, releases nothing and starts nothing again, and waits to be contained. So
//!   does a teardown that passes its deadline, whatever its stops had proven. No status of the table names
//!   such an end. On a listed host the mark stands beside the held process, and where that process is ended
//!   from outside the boot's next start is refused with status 10.
//! - A store request that ends unknown or fails as unavailable ends the cycle: the tenure ends on the turn
//!   that reads it, the run ends with the cycle's status, and the next start follows a reset. So ends a run
//!   that holds no proof that its cycle named no end: one whose incarnation returned no store client, one
//!   whose incarnation or park ended on an unwind, and one whose process kept a panic, a store job's on the
//!   lane's thread among them. A panic that stood in no store call ends its run the same way.
//! - A run that was given a status descriptor publishes through the incarnation function's link with the
//!   status period, and a relay on a thread of its own, placed on the recovery CPUs, takes each status of
//!   the link's cell and writes it to that descriptor as one frame of the link codec, whole or not at all:
//!   the `Starting` status first, which the incarnation waits a status period at the most for the relay to
//!   take; then the tenure's statuses and a park's; and last each status the cell still holds at the
//!   incarnation's end and the final status the incarnation returned unpublished (`tenure`). A run with no
//!   status descriptor publishes to a cell that nothing takes from, and its tenure publishes no status.
//! - The statuses stand in one table (`exits`), which the usage text prints.
//!
//! What this build leaves out: a link to a host agent (the statuses go to a supervisor's pipe alone, and the
//! link's inbox takes the witness of a lab nomination alone) and the retirement intake. The lookup of a peer's
//! instance answers from the configuration's `host.<n>` lines, and for a host with no such line it answers
//! none. The record files of the state directory are the supervisor's (the module `supervise`), which takes
//! each open's line and each registrant line from this run's standard output, and reads this run's status
//! against the table of `exits` (`exits::exited`).

mod exits;
mod hold;
mod lines;
mod stage;
mod start;
mod tenure;

#[cfg(test)]
pub(crate) use exits::ENDS;
pub(crate) use exits::exited;
pub(crate) use start::{Words, invoked, mapped};

#[cfg(test)]
pub(crate) mod tests;
