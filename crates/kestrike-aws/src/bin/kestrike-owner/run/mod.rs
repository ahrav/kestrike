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
//!    policy), with the storage and the endpoint's caps the plan gives over it. A refusal of the
//!    configuration, of the key file, of the plan or of the caps ends the run with status 2 and the refusal.
//!    A sample of the thread's CPUs that fails, ahead of the plan, and a storage the host does not
//!    initialize end it with status 1. Each stands ahead of the owner lock and of the first device, store or
//!    port.
//!    `time_namespace::check` runs after `Plan::of` and before `plan.storage`.
//! 3. Startup sets up both stream handoffs, installs the stop guard, and acquires the state directory's owner
//!    lock. The stop guard remains active until the run's last line drains. Failure to acquire the owner lock
//!    ends the run with status 1.
//! 4. Under the lock it checks the mark of the boot at its current name (`quiet_boot`). Behind that check,
//!    ahead of the full admission of the marks and ahead of the lay of this start's own mark, it says which
//!    clock source it loaded, by one line on standard error that holds the word `segment` or `fixture`, and
//!    builds the incarnation's two clock providers from the configuration's key `clock` (`clock`): under
//!    `fixture`, which a file with no such line reads as, two lab clocks, and under `segment` two readers of
//!    the bounded-clock daemon's segment, of which the one for the volume's attachment polls for a first
//!    trusted reading within a budget of 5 s. The wait owns no mark of this start. A construction the reader
//!    refuses ends the run with status 1. A segment that is absent or reads untrusted ends no run: the
//!    construction succeeds, a warm load then judges its own reading by its own checks, and a fill that is
//!    published under an untrusted reading takes an absent pair. Then the marks are admitted, at the mark's
//!    name and at each name a removal set it aside to.
//! 5. The verified assignment, the qualification and both lab gates and the file store's client follow. An
//!    end here is status 1.
//! 6. The dataplane comes up with the owner role's stage. The stage takes the bound claim of the mapped device
//!    entry before any dataplane acquisition. If the claim succeeds, the stage attaches the volume's controller with the medium
//!    withheld, and the start's body calls the incarnation function over the Linux platform, the disk, the
//!    dataplane's transport, the file store, the configured listing, the two clock providers and the boot
//!    clock, with the incarnation `N` and the label `LABEL` of the volume's last end.
//! 7. A SIGTERM sets the stop flag. A tenure ends on it stopped, through its teardown, and a park ends on it
//!    stopped: status 0. A bring-up ends on it held, status 4: the library withdraws a bring-up's storage on
//!    a stop request, and a withdrawn bring-up ends held and is settled through its fallback.
//! 8. Behind an end that left no device in reach of memory the mark the start laid is lifted, or the run's
//!    last line names the lift's refusal, both handoffs are drained, and the status names the end.
//!    Behind a single volume's bring-up that returned its report, a refused start among them, and a release
//!    that left a device in reach of memory on a listed host (`DmaObserved::listed`), the run's end is
//!    `End::Left` in the place of a stop, a deposal, a standby's wait and a planned end, and a start that
//!    was refused, a rerun that is not planned, a hold, a fault and the end of a store cycle keep their own
//!    (`start::left`).
//!
//! What a run keeps:
//!
//! - The gates come from the lab constructors alone, over the qualification of the assignment that verified
//!   under the locked state directory's host key; a default build compiles none of this module.
//! - The admission of its places holds the state directory, and the store's directory where one stands, by a
//!   descriptor each and reads no entry of the store. The open of the file store's client (`lab_client`),
//!   behind the gates, sweeps the store's staging entries, loads the shard record and loads the watermark,
//!   or writes a first one, itself: these stand ahead of the client and of its tally, on a start that
//!   reaches no incarnation as well, and one that fails ends the start short, with status 1. Every record
//!   the incarnation reads or writes goes through that one client.
//! - The dataplane's values and the endpoint's caps come from the judged plan, each by one call, and the
//!   serving values from the plan as well. Nothing of them is read from the configuration a second time.
//! - The clock a run reads is the one its configuration names, in both places that read one: the judgment of
//!   a planned restart's next start and the volume's attachment each take a provider of the one function
//!   that builds both (`clock`). No reading changes the kind: under `segment` a segment that is absent, that
//!   nobody writes or that reads untrusted leaves both providers its readers, and the lab clock stands in
//!   for neither. A run under `fixture` is no evidence for a trusted clock or for expiry across a restart,
//!   and a change of the word over a volume that is kept goes with a wipe of the volume and a `reset`: no
//!   record names the provider that wrote a deadline, and no code checks it.
//! - The library writes each open's line, once, to the handoff in front of standard output; the binary formats
//!   no open. A refused open's line stands ahead of the stop, and the run's end drains the handoff, so the
//!   journal of the process's standard output holds one line for each open.
//! - This build runs no standby's wait. A host the records name standby ends its run at the wait's first view
//!   period, ahead of its first role read, with the status of a waiting role and one line on standard error
//!   that says so; a host in no role the incarnation function runs ends with the same status.
//!   NOT KEPT where that end leaves a device in reach of memory on a listed host: such a run ends with
//!   status 13, or with status 8 where a line of the run was not written whole (`start::left`,
//!   `lines::written`); on a host whose IOMMU contains its devices the process does not end behind such an
//!   end, and the status is kept where the release proved each stop and each line was written whole.
//! - A mark that this start laid is lifted behind a proven stop of this process alone. A mark of the running
//!   boot that an earlier process left is lifted by a start's proof of a quiet controller (`quiet_boot`),
//!   which ends that start, and a mark of another boot by the admission that reads it stale. The run reads
//!   no option, no environment word and no operator's word for a mark.
//! - A store request that ends unknown or fails as unavailable ends the cycle: the tenure ends on the turn
//!   that reads it, the run ends with the cycle's status, and the next start follows a reset. So ends a run
//!   that holds no proof that its cycle named no end: one whose incarnation returned no store client, one
//!   whose incarnation or park ended on an unwind, and one whose process kept a panic, a store job's on the
//!   lane's thread among them. A panic that stood in no store call ends its run the same way.
//!   NOT KEPT by the program alone. A reset is owed before another cycle behind each such request and each
//!   such run, whatever the end reads. Where the incarnation's own client tallies the request, the tenure can
//!   end on the turn that reads it and the run can end with the cycle's status. A request of the client that
//!   prepares the first records, ahead of that client, is returned as a line and the start ends short, with
//!   status 1, and that tally is not read as a cycle end. A device stop that stays unproven, or a process
//!   that is contained or parked before a cycle status is chosen, can end with another status or with no
//!   status. Those are not all the roads. The supervisor starts no next child only behind status 2 and
//!   status 9. A supervisor started anew reads no earlier reset obligation, and a start by hand is held to
//!   nothing. Where the end is not status 9, the act is the one `docs/known-failures.md` states under "When
//!   a clean stop is not shown".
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
//! link's inbox takes no message), the standby's wait, and a retirement intake that keeps a
//! request: the run's intake refuses a restart's request to retire, and the run drops it with the incarnation's
//! end. No peer of a restart is bound, since the lookup of a standby's instance answers none. The two record
//! files of the state directory are the supervisor's (the module `supervise`), which takes each open's line from
//! this run's standard output, and reads this run's status against the table of `exits` (`exits::exited`).

mod clock;
mod exits;
mod hold;
mod lines;
mod ranges;
mod relayed;
mod stage;
mod start;
mod tenure;

#[cfg(test)]
pub(crate) use exits::ENDS;
pub(crate) use exits::exited;
pub(crate) use start::{Words, invoked};

#[cfg(test)]
pub(crate) mod tests;
