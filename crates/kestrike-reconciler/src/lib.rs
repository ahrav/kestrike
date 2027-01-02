//! The zone reconciler service: the shell around `kestrike::failover::zone_loop` for one zone. It validates its
//! configuration ([`config`]) and the fleet directory file ([`directory`]), builds its AWS clients ([`aws`]), keeps
//! the store client's durable watermark in a locked state directory ([`state`]), and runs the loop ([`run`]) over
//! the zone's read sources ([`sources`]) until a stop signal ([`signal`]), publishing each tick's status
//! ([`status`]). Beside the service, one command makes reads only and writes nothing: [`verdict`] calls the zone's
//! volume listing once and prints the loop's verdict for each listed volume, and [`process`] runs it over the
//! process's boot clock and standard streams for the binary. Three more write no file and send no request: [`check`]
//! reads a candidate directory file by the checks a tick applies to the directory file and compares it by the
//! loop's succession rule, `marks` ([`cli::Command::Marks`]) reads one watermark file and prints its format and its
//! marks, and `format-set` ([`cli::Command::FormatSet`]) reads the regular file at `/proc/self/exe` alone,
//! which on the kernel's own `/proc` is the file the kernel started, the program's own executable where it is
//! started by its path, and prints the format set its build declares, with no configuration and no state
//! directory. Two more read what a sealed record holds and write nothing ([`viewers`]): `sealed` prints the zone
//! part of the sealed status in the state directory, which it reads without the directory's lock and authenticates
//! under the status key, and `report` prints one host report file, authenticated under its writer's report key of
//! the directory file ([`host_report`] renders it). One more starts no file that it names and writes nothing
//! ([`running_file`]): `running-file` prints the SHA-256 of the file that the unit's main process executes at the
//! word's read and of each executable the deployment can start. The operator's guide is
//! `docs/agents/reconciler.md`. Three words work on the entries that builds leave of themselves in the store
//! table ([`builds`]): `builds-enter` puts this build's entry and writes nothing else, `builds-origin` makes the
//! origin of the table's list of entries for a table that holds no record, and `builds-capture` prints the
//! capture that `kestrike-record builds` reads. Each opens the store table and neither the state directory nor
//! a zone listing. [`run`] reads its own build's entry once and puts none.
//!
//! STANDBY-GATE: the reconciler's standby, census, replacement and flip steps take a `StandbyGate` or an
//! `OperatorRelease`, whose constructors exist only in `kestrike`'s own test builds and, for `StandbyGate`, in a
//! build under the lab cfg, which this crate names nowhere. [`run`] moves its `Reconciler` into `ZoneLoop::new`
//! and calls only `ZoneLoop::tick` and `ZoneLoop::deadline`, the survey makes reads only, and the binary constructs
//! the store table and the zone listings alone. [`verdict`] takes no gate: it calls the volume source and the
//! loop's volume memory, and no step of the reconciler. The words of [`viewers`] take none: each reads files and
//! prints, and calls no step of the reconciler. [`running_file`] takes none: it reads files and the service
//! manager's replies, and calls no step of the reconciler. Naming the gate's constructor here fails to compile:
//!
//! ```compile_fail,E0599
//! let _ = kestrike::failover::reconcile::StandbyGate::qualified();
//! ```
//!
//! The gate's type is public, so the failure above comes from the constructor alone:
//!
//! ```
//! fn gated(_: Option<kestrike::failover::reconcile::StandbyGate>) {}
//! ```

pub mod aws;
pub mod base;
pub mod builds;
pub mod change;
pub mod check;
pub mod cli;
pub mod config;
pub mod directory;
pub mod file;
pub mod host_report;
pub mod install;
pub mod part;
pub mod process;
pub mod run;
pub mod running_file;
pub mod signal;
pub mod sources;
pub mod state;
pub mod status;
pub mod verdict;
pub mod viewers;

#[cfg(test)]
mod aliased_inputs_tests;
#[cfg(test)]
mod fixture;
#[cfg(test)]
mod fixture_tests;

#[cfg(test)]
#[path = "../../kestrike/src/scratch.rs"]
#[allow(
    dead_code,
    reason = "the fixture makes its directories under the system temporary directory with `own_dir` alone"
)]
mod scratch;

#[path = "../../kestrike/src/bind/local_fs.rs"]
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the service reads a link's file system type with `type_of` alone"
    )
)]
mod local_fs;
