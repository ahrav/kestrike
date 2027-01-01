//! The lab build's word `run`: one incarnation of an owner on one owner host, from its configuration and keys
//! to a serving tenure or to the incarnation's one exit, with each open's line on standard output and a
//! status that names the end.
//!
//! `run --config FILE --incarnation N --ended LABEL --takeover STATE`, with `--state DIR --volume ID --host N
//! --attachment I --owners K --status-fd D` behind them where a supervisor starts the run, in this order:
//!
//! 1. The command line is read: `N` is the incarnation its starter assigns the run, and `LABEL` the label of
//!    the volume's last end, or `none`. Another form ends the run with status 2 and the usage text. `D` is
//!    the number under which a supervisor left the write end of its status pipe open for the run: the run
//!    takes a descriptor of its own on that end, and a `D` that names no such end ends the run with status 2
//!    and one line that says so, ahead of the configuration.
//!    The five values between the one form and the descriptor's words are what the run's supervisor holds
//!    from its own load: the state directory, the volume of its mappings, the host's number, the
//!    instance of the host's own attachment and the count of the drive's owners. A run that is handed
//!    them serves under them or does not serve (HELD-TO-ITS-SUPERVISOR of `start`): where its own load
//!    of the file names another state directory, host, instance or count of owners, it ends right
//!    behind step 2's admission of the configuration's places with status 2 and one line that names
//!    both values, and where the mappings record another volume, right behind their read, ahead of
//!    the table's open. The descriptor and the five values stand together or not at all: a run that
//!    names one without the other, as a supervisor of a build ahead of the values starts its child,
//!    ends right behind that admission with status 2 and one line that says so. A run that names
//!    neither was started by no supervisor: right behind that admission it takes the supervisor's lock
//!    of the state directory without waiting, reads the supervisor's record under it and ends with
//!    status 9 behind a cycle's end that no reset has emptied, and it keeps that lock to its owner
//!    lock (`unreset` of `start`).
//! 2. The configuration at `FILE` is loaded and its places are admitted, as for `init` and `reset`
//!    (`lab_provision`): its state directory is private to its user, and neither the configuration nor the key
//!    file stands under a name that a record write, the owner lock's sweep or the mark of the boot takes. Then
//!    the key file its `keys` line names is loaded, for that configuration's own clients and PUT grant, and
//!    then every value of the start that has a constructor of its own is built from the configuration
//!    (`Plan::of`: the wire's ports and client addresses, the storage's sizing, the arena's pools, the capture
//!    policy), with the storage and the endpoint's caps the plan gives over it. The plan's layout is the
//!    one the store's record of the volume holds: ahead of the plan the run of one owner opens the table the
//!    configuration names (`table::opened`) and sends it one read of that record (`lab_layout`), which
//!    writes nothing, takes no lock and makes no store client and no watermark. A refusal of the
//!    configuration, of the key file, of the plan or of the caps ends the run with status 2 and the refusal,
//!    and so does a table that holds no record of the volume, with one line that names the word that seeds
//!    one: the layout is a value the start is planned from. A sample of the thread's CPUs that fails, ahead
//!    of the plan, a table that does not open or answer, a value under the volume's key that is no record
//!    of that volume, and a storage the host does not initialize end it
//!    with status 1 and one line. Each stands ahead of the owner lock, of
//!    the first device or port and of the store's first write.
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
//! 5. The verified assignment, the qualification and both lab gates and the store session's client follow,
//!    the client over the table the plan read, under the watermark log of the state directory (`lab_store`).
//!    An end here is status 1.
//! 6. The dataplane comes up with the owner role's stage. The stage takes the bound claim of the mapped device
//!    entry before any dataplane acquisition. The claim requires the mark of the instance that the entry's
//!    bind recorded, which a mappings record of format 5 holds: over an entry of format 4, which holds none,
//!    a run that reaches the claim, behind the bring-up's own check of its inventory, ends there with status
//!    1 and nothing of the dataplane acquired. If the claim succeeds, the stage attaches the volume's
//!    controller with the medium withheld, and the start's body calls the incarnation function over the
//!    Linux platform, the disk, the dataplane's transport, the store session's client, the configured
//!    listing, the two clock providers and the boot clock, with the incarnation `N` and the label `LABEL` of
//!    the volume's last end.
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
//!   earlier build left one, by a descriptor each and reads no entry of it. The store of a run of one owner is the table the
//!   configuration names, the one two owner hosts read, and that run opens it once, ahead of the plan. The
//!   open of the store session's client (`lab_store`), behind the gates, sweeps the watermark log's staging
//!   entries and loads the watermark itself, and sends the store no request: these stand ahead of the
//!   client and of its tally, on a start that reaches no incarnation as well, and one that fails ends the
//!   start short, with status 1. The open records no watermark, so a state directory with no watermark log
//!   is refused there: a reset alone records one. Every record the incarnation reads or writes goes
//!   through that one client.
//! - The dataplane's values and the endpoint's caps come from the judged plan, each by one call, and the
//!   serving values from the plan as well. Nothing of them is read from the configuration a second time.
//! - The clock a run reads is the one its configuration names, in both places that read one: the judgment of
//!   a planned restart's next start and the volume's attachment each take a provider of the one function
//!   that builds both (`clock`). No reading changes the kind: under `segment` a segment that is absent, that
//!   nobody writes or that reads untrusted leaves both providers its readers, and the lab clock stands in
//!   for neither. A run under `fixture` is no evidence for a trusted clock or for expiry across a restart,
//!   and a change of the word over a volume that is kept goes with a new cycle: no record names the
//!   provider that wrote a deadline, and no code checks it. For one owner the cycle is the wipe of the
//!   volume, the emptying of the table's records of the volume and `reset --config FILE fresh`, since
//!   behind a wipe and a `reset` alone a shard that has served is refused at its next start. For several
//!   owners of one drive it is the wipe and a `reset`, which empties their file store.
//! - The library writes each open's line, once, to the handoff in front of standard output; the binary formats
//!   no open. A refused open's line stands ahead of the stop, and the run's end drains the handoff, so the
//!   journal of the process's standard output holds one line for each open.
//! - This build runs no standby's wait. A host the records name standby ends its run at the wait's first view
//!   period, ahead of its first role read, with the status of a waiting role and one line on standard error
//!   that says so; a host in no role the incarnation function runs ends with the same status.
//! - A mark that this start laid is lifted behind a proven stop of this process alone. A mark of the running
//!   boot that an earlier process left is lifted by a start's proof of a quiet controller (`quiet_boot`),
//!   which ends that start, and a mark of another boot by the admission that reads it stale. The run reads
//!   no option, no environment word and no operator's word for a mark.
//! - A store request that ends unknown or fails as unavailable ends the cycle: the tenure ends on the turn
//!   that reads it, the run ends with the cycle's status, and the next start follows a reset. So ends a run
//!   that holds no proof that its cycle named no end: one whose incarnation returned no store client, one
//!   whose incarnation or park ended on an unwind, and one whose process kept a panic, a store job's on the
//!   lane's thread among them. A panic that stood in no store call ends its run the same way.
//! - A start behind a cycle's end is held to the reset by the supervisor's record of the state directory,
//!   which holds each child's end and which a `reset` empties. A supervisor reads it ahead of its first
//!   child (RESET-AHEAD of its shell), so a run that a supervisor started reads no record. A run whose
//!   command line names no status descriptor was started by none, and reads the record by itself, right
//!   behind its configuration and ahead of its key file: where the record's last end is a child's exit
//!   with the cycle's status, the run starts nothing and ends with that status and one line that names
//!   the reset. A state directory with no record holds no start, so an owner that no supervisor ever ran
//!   over it is outside the rule; and a record that stands and does not read ends the run with status 1.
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
//! end. No peer of a restart is bound, since the lookup of a standby's instance answers none. The record files of the state directory are the supervisor's (the
//! module `supervise`), which takes each open's line and each registrant line from this run's standard
//! output, and reads this run's status against the table of `exits` (`exits::exited`).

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
pub(crate) use start::{Handed, Words, invoked, mapped_on};

#[cfg(test)]
pub(crate) mod tests;
