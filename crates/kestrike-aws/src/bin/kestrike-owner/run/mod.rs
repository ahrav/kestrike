//! The lab build's word `run`: the command line of one incarnation of an owner, the values of its start, each
//! judged ahead of every access, and the dataplane's start and release under the owner's stage and the rule
//! of the boot's mark.
//!
//! `run --config FILE --incarnation N --ended LABEL`, in this order:
//!
//! 1. The command line is read: `N` is the incarnation its starter assigns the run, and `LABEL` the label of
//!    the volume's last end, or `none`. Another form ends the run with status 2 and the usage text.
//! 2. The configuration at `FILE` is loaded and its places are admitted, as for `init` and `reset`
//!    (`lab_provision`): its state directory is private to its user, and neither the configuration nor the key
//!    file stands under a name that a record write, the owner lock's sweep or the mark of the boot takes. Then
//!    the key file its `keys` line names is loaded, for that configuration's own clients and PUT grant, and
//!    then every value of the start that has a constructor of its own is built from the configuration
//!    (`Plan::of`: the wire's ports and client addresses, the storage's sizing, the arena's pools). A refusal
//!    of any ends the run with status 2 and the refusal, ahead of the owner lock and of the first device or
//!    port.
//! 3. The start binds its thread to the owner's CPU, which it sampled once beside the recovery CPUs, installs
//!    the stop guard and takes the state directory's owner lock. An end here is status 1.
//! 4. Under the lock it reads the mark of the boot. A mark of the running boot, or one it cannot read or tell
//!    stale, ends the run with status 10, with no hugepage taken and no device touched; a mark of another
//!    boot is removed, and a removal that fails ends the run with status 10 as well. On a host its
//!    configuration lists as one that may run without an IOMMU the start then lays the mark. It then reads
//!    the mappings and holds them to the host's instance and boot as its own reader gave them: where that
//!    pair does not read, or the mappings are another's, the run ends with status 1.
//! 5. The dataplane comes up with the owner role's stage. The stage takes the bound claim of the mapped device
//!    entry ahead of every acquisition, and the claim of an entry read from the mappings file is refused, since
//!    the file's format holds no mark of the instance a bind bound: a run that reaches the claim, behind the
//!    bring-up's own check of its inventory, ends there on every host, with status 1 and nothing of the
//!    dataplane acquired. Behind a claim that held the stage attaches the volume's controller with the medium
//!    withheld, the start's body hands the transport back at once, and the release stops and detaches the
//!    controller and the port.
//! 6. Behind a release that left no device in reach of memory the mark the start laid is lifted, or the line
//!    names the lift's refusal, and the word ends: one line says so, and the status is 1. This build runs no
//!    incarnation.
//!
//! What a run keeps:
//!
//! - It constructs no gate, opens no store's record and runs no recovery. The admission of its places holds
//!   the state directory, and the store's directory where one stands, by a descriptor each and reads no entry
//!   of the store.
//! - The dataplane's values come from the judged plan by one call, and nothing of them is read from the
//!   configuration a second time.
//! - A mark of the running boot is lifted by a proven stop of this process alone, and a mark of another boot
//!   by the admission that reads it stale. The run reads no option, no environment word and no operator's
//!   word for a mark.
//! - Behind a start or a stop that leaves a device in reach of memory, and behind a bring-up that unwinds,
//!   on a host with an IOMMU and on one without, the process does not end: it prints the cause once, keeps
//!   its custody, the owner lock and the arena where the release left it mapped, and waits to be contained.
//!   So does a teardown that passes its deadline, whatever its stops had proven. No status of the table
//!   names such an end. On a listed host the mark stands beside the held process, and where that process is
//!   ended from outside the boot's next start is refused with status 10.
//! - The statuses stand in one table (`exits`), which the usage text prints.

mod exits;
mod hold;
mod stage;
mod start;

pub(crate) use start::invoked;

#[cfg(test)]
mod tests;
