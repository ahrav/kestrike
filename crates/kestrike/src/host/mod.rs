//! The host composition: the owner process that serves one attached cache volume through the failover sequences.
//! One owner process runs per attached volume. Each run of it, an incarnation, derives its role from the volume
//! record and the shard record ([`recover::role`]), acquires at most one tenure through the sequence that role
//! names, and ends through one [`Exit`]. A waiting standby runs one takeover per accepted nomination until one
//! acquires its tenure or ends the incarnation. [`config`] reads an owner's configuration file and [`keys`] its
//! clients' principal key file, each refusing a bad file by its key before any device or store access.
//! [`inputs`] builds the values the sequences and the owner's poll take, and
//! computes the peers they bind.
//! [`fencer`] adapts any reservation-capable driver to the device halves of the restart, the fresh first acquisition
//! and the takeover before the volume attaches. [`recover::recover`] runs a restart or fresh role's sequence through
//! it, and [`serve::bring_up`] takes the tenure that sequence acquired to a `Live` owner endpoint, or hands over the
//! final status of a bring-up that holds on a refused warm load, that ends on a setup fault or that holds over a
//! root of an unsupported version. [`serve::serve`]
//! polls that owner until one exit ends the tenure and tears it down, and [`serve::wait`] holds a parked process,
//! which leaves when its role changed. [`recover::stand_by`] is the wait of a standby or unnamed host: it publishes
//! the wait's status to the host agent, enrolls an attached host's pair and runs the takeover a nomination starts.
//! [`lane`] runs a serving tenure's store requests on a thread apart from the owner's, and [`duties`] submits them
//! from each serving turn.
//! [`incarnation`] composes these into one incarnation: its phases publish the `Starting` status ahead of the role
//! read and the recovery, hold a standby's wait and the takeover a nomination starts, settle a bring-up that
//! ended short of `Live`, and run one serving turn, and its driver
//! runs them to the incarnation's one exit. A refused open keeps its [`cause`] as a typed value, and the driver
//! offers each open's outcome once, as one line, to a writer its caller passes.
//! [`cycle`] reads from a store client's tally whether a request ended unknown or failed as unavailable, which
//! ends the cycle of an owner whose store ties a value to no cycle.
//! [`plan`] builds, from an owner's configuration and ahead of any device, store or port, the values of a start
//! that have a constructor of their own: the storage's sizing, the arena's pools, the endpoint's fixed memory,
//! the wire's addressing and the serving values of the start's incarnation, with the capture policy's
//! configuration and the roll cap.
//! [`link`] is the owner-agent codec, the status cell an owner publishes to and the inbox that queues inbound
//! `Nominate`, `Peer`, and `Request` messages for the owner.
//! [`agent`] is the host agent's turn: it sends heartbeats and indirect probes, answers other hosts' probes, seals
//! the host report once per period and nominates the local standby process.
//! [`report_writer`] is the road of those sealed reports to the zone's store: a place for one seal behind the
//! agent's report seam, and the writer that hands the seal it took last on as the host's one report record.
//! [`supervise`] is the supervisor's policy for one volume's incarnations, as a value its caller steps: it decides
//! each start with its incarnation, the backoff between incarnations, the hand-over of an ended incarnation's
//! final status and the stop, and holds STARTING-ORDER's supervisor side.
//! [`bounded`] runs `body` within one unwind boundary. The panic hook records the calling thread's first panic
//! in its innermost `bounded` call.
//! `lab`, which compiles under the lab cfg alone, is the door to the items a lab build of the owner binary
//! reaches beside the gates' lab constructors.
//!
//! Invariants:
//!
//! - HOST-GATE: every entry point that drives a device or a store write for an owner process takes a [`HostGate`].
//!   Test builds construct one, and so does a build under the lab cfg from a qualification, which names the
//!   instance and the volume of an assignment that verified under the key its caller passed ([`gate`]). The gate
//!   binds no host and no volume: that the key is the host's own and the names are the running host's is the
//!   caller's to show. No manifest, Cargo configuration, workflow or unit file sets that cfg, so no
//!   production path reaches the composition.
//! - ROLE-LICENSES-NOTHING (`NoEpochReuse`, `RecordsBeforeDevice`): the role read issues at most two store reads and
//!   no store write, and touches no device; its shard read may persist a raised watermark to the client's local log.
//!   Each sequence rereads its own records at its step 1 and mints its session only from its own acknowledged write,
//!   so a role that the records stopped supporting refuses at that step.
//! - READ-ORDER: the role read takes the volume record before the shard record, as every check of
//!   `failover::poll` does.
//! - STARTING-ORDER: the incarnations of one volume run one at a time and publish to one status cell. The
//!   supervisor that starts them gives each the [`link::Incarnation`] that [`link::Incarnation::next`] assigns after
//!   the volume's last one, and every status the incarnation publishes carries it. An incarnation publishes a
//!   `Starting` status before its recovery runs, and may wait for [`link::StatusCell::waiting`] to read `false`, for
//!   at most one status period ([`duties::STATUS_US`]), before its sequence runs. The supervisor finishes or abandons
//!   the previous incarnation's [`recover::hand_over`] before the next incarnation publishes, so a final status never
//!   replaces a successor's untaken one in the cell, and the agent drops a predecessor's status it takes after a
//!   successor's (INCARNATION-ORDER in [`agent`]). The agent's held-restart latch
//!   (HELD-RESTART-LATCH in [`agent`]) clears on that `Starting` status when the exit label is absent or differs
//!   from `held`. The restart grace begins when the agent first accepts a `Starting` status labelled `held`
//!   or a notice of a later incarnation whose statuses its caller does not read (`Inputs::unread` in
//!   [`agent`]): the latch persists until the grace expires, a later volume status or sync clears the
//!   latch, or the agent's caller says that the volume's store was erased (`Agent::erased`), so a report
//!   can carry the earlier latch past the new incarnation's bump.
//! - ONE-EXIT: an incarnation's recovery attempt ends through exactly one [`Exit`]. The exits that park keep the
//!   process running with no device while it rereads its role, and the process leaves the park through
//!   `Rerun::RoleChanged` with no second attempt; the others end the process, and its next incarnation derives its
//!   role again.
//! - LENT-DROPS: a value that a caller lends [`incarnation::incarnate`], [`recover::recover`],
//!   [`recover::stand_by`] or [`serve::bring_up`] runs the caller's code as it drops, and a drop that unwinds
//!   while another unwind passes it ends the process. The host contains the drop of four such values, each
//!   inside an unwind boundary apart from the others', on the paths named here. A contained drop that unwinds
//!   changes the exit of the end that holds it to `Rerun::Unwound` and keeps what that end carries, as the
//!   function that drops it states; behind an unwind that leaves, that unwind goes on with its own payload.
//!   - The serving clock that no authority took: at the periods' refusal of `incarnate`, at each end of
//!     [`incarnation::begin`] ahead of its sequence and of the wait, at each return of `recover` and of
//!     `stand_by` with no tenure, and behind an unwind of the caller's code inside the wait of `stand_by`. A
//!     clock that an authority took drops with that authority, and that drop is contained where no volume took
//!     the authority: a success of `recover` or of `stand_by` whose fencer kept a command or whose lent closure
//!     unwound as it dropped, a standby's tenure that `incarnate` ends ahead of its bring-up, and a start-up of
//!     `bring_up` that is refused ahead of the volume's attach or by it, or whose attach-shape check or attach
//!     unwinds. The attach takes the authority at its claim of the storage: a refusal and an unwind ahead of
//!     the claim leave it with the start-up, which drops it, and behind the claim the attach drops it itself,
//!     where its command table's build refuses or unwinds, and reports no drop that unwound there. A volume
//!     that took the authority drops it contained on one path: behind an unwind of the transport's ring read
//!     or of the nonce fill inside the owner's start, which drops its bundle inside a boundary.
//!   - The vetting step that `begin` did not call: in `incarnate`, at the periods' refusal, behind each return
//!     of `begin` and behind an unwind that leaves through `begin`.
//!   - The connect closure that was never called: at the periods' refusal of `incarnate`, at each end of
//!     `begin` ahead of a fencer, at each release of the fencer by `recover` and by `stand_by`, and behind an
//!     unwind of the caller's code inside the wait.
//!   - The admission closure of a single-reach fencer, called or not: at each release of the fencer by
//!     `recover` and by `stand_by`, and behind an unwind of the caller's code inside the wait.
//!     When `unserved` returns `Some(fault)`, `incarnate` drops the uncalled admission closure from
//!     [`incarnation::Single`] through `unsequenced`. `begin` and `standby` also discard it through `unsequenced`.
//!     [`fencer::Fencer::release`] contains nothing itself: a fencer that another caller releases or drops
//!     takes both closures with it in that caller's frame. A refused [`fencer::Fencer::single_reach`] built
//!     no fencer, and its cleanup is the constructor's, at no release of the host's: it drops the two closures
//!     it was given, each inside a boundary of its own, ahead of its check's return.
//!
//!   Every other value a caller lends drops outside those boundaries, in the frame that holds it, as that frame
//!   returns or as an unwind passes it, and drops without unwinding: the driver, a fencer's table and the
//!   transport, in a custody, in a result or in a frame that unwound; a connect closure that was called, which
//!   drops what it holds as its call ends, while its frame still holds the driver it built; a serving clock
//!   inside a volume, on every path but the one named above; the nonce fill of a start-up; the view period,
//!   the nominations, the witness clock and the persist step of a standby's wait; and every other closure,
//!   writer and source these functions take. A caller whose value cannot hold to that lends a reference to it,
//!   or a closure that owns nothing. The rule withdraws no guarded drop, stop, typed refusal or payload that the
//!   text of one of these functions states.

// The tests of the modules declared below this macro build in the
// `failover_unit` test target, whose root keeps what `failover_unit_test!`
// receives.
#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::failover_unit_test! { $($test)* } };
}

pub mod agent;
#[cfg(any(test, kestrike_lab))]
mod built_here;
pub mod cause;
pub mod config;
pub mod cycle;
pub mod duties;
pub mod exit;
pub mod fallback;
#[cfg(kani)]
mod fallback_kani;
pub mod fencer;
pub mod gate;
pub mod gone;
pub mod incarnation;
pub mod inputs;
pub mod keys;
#[cfg(kestrike_lab)]
pub mod lab;
pub mod lane;
pub mod link;
pub mod owner_body;
pub mod owners;
pub mod owners_fit;
pub mod panic_note;
pub mod plan;
#[cfg(any(test, kestrike_lab))]
mod provision;
pub mod range_process;
pub mod range_serves;
pub mod range_tenure;
pub mod ranges;
pub mod recover;
pub mod renewal;
pub mod report_writer;
pub mod serve;
pub mod several;
pub mod several_start;
pub mod supervise;
#[cfg(kani)]
mod supervise_kani;
#[cfg(any(test, kani))]
mod supervise_rules;
pub mod time_namespace;
pub mod turns;

pub use crate::net::serving::StopWord;
pub use agent::Agent;
#[cfg(kestrike_lab)]
pub use built_here::{BuiltElsewhere, BuiltHere};
pub use duties::Duties;
pub use exit::{Exit, Refusal, Rerun};
pub use gate::HostGate;
#[cfg(kestrike_lab)]
pub use gate::LabQualification;
pub use incarnation::incarnate;
pub use inputs::Inputs;
pub use lane::{Done, Job, Lane};
pub use link::{Inbound, Incarnation, Link, Status};
pub use panic_note::{PanicNote, bounded};
pub use recover::{
    Acquired, Ended, Reached, Recovery, Role, Settling, Signals, Sources, Tenure, hand_over,
    held_load_status, held_status, recover, role, stand_by, survey,
};
pub use renewal::Renewal;
pub use serve::{
    Attachment, BringUp, Custody, Endpoint, Handover, Served, Teardown, Unbrought, bring_up, serve,
    teardown, wait,
};

#[cfg(test)]
mod agent_composed_tests;
#[cfg(test)]
mod agent_hosts_tests;
#[cfg(test)]
mod agent_partition_oracle_tests;
#[cfg(test)]
mod agent_restart_tests;
#[cfg(test)]
pub(crate) mod exit_tests;
#[cfg(test)]
pub(crate) mod fencer_tests;
#[cfg(test)]
mod first_end_tests;
#[cfg(test)]
pub(crate) mod first_start_host_fault_tests;
#[cfg(test)]
mod held_shape_key_tests;
#[cfg(test)]
mod inputs_tests;
#[cfg(test)]
pub(crate) mod recover_reach_tests;
#[cfg(test)]
mod recover_tests;
#[cfg(test)]
mod standby_tests;
#[cfg(test)]
mod starting_replay_tests;
#[cfg(test)]
mod wait_tests;
