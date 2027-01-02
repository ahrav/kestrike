#![cfg(all(target_os = "linux", target_pointer_width = "64"))]
//! Kestrike's AWS client: one SigV4-signed blocking HTTPS request
//! per `Client::send`, under one deadline, with instance-role credentials
//! read through IMDSv2. The crate builds on 64-bit Linux, where
//! `kestrike::bind` provides the metadata client.
//!
//! The [`ec2`] module holds the reconciler's EC2 reads over that client
//! and, in `ec2::VolumeActions`, its create, attach and detach requests.
//!
//! The package's binary `kestrike-owner` (`src/bin/kestrike-owner/`), the
//! owner process of a lab host, refuses every invocation with exit status
//! 2 in a default build, which prints one line, its refusal; where its
//! standard error refuses that write the status is 2 still, standard
//! output stays empty and no complete line is owed: the stream holds
//! none of it or a prefix of it. A build under
//! the lab cfg first tries a line on standard error that names it a lab
//! build. It answers fourteen words, `init`, `reset`, `format-set`,
//! `retire`, `abandon`, `run`, `supervise`, `status`, `launch`, `start`,
//! `kill`, `supervised-restart`, `stop` and `page`. Started with
//! `--version` or `-V` as its one word, it writes `kestrike-owner` and the
//! source revision its build command recorded to standard output where
//! its start and that write succeed; the binary's root comment states the
//! statuses and the ends of a start or a write that fails. It refuses
//! every other invocation behind the lab line.
//! The serving composition of `kestrike::host` stands behind
//! the host gate and the standby gate, whose lab constructors compile under
//! the lab cfg alone; this library names that cfg nowhere. Naming either lab
//! constructor in a default build of this library fails to compile:
//!
//! ```compile_fail,E0599
//! let _ = kestrike::host::HostGate::lab;
//! ```
//!
//! ```compile_fail,E0599
//! let _ = kestrike::failover::reconcile::StandbyGate::lab;
//! ```
//!
//! Both gate types resolve by those paths in a default build, so each block
//! above fails on the constructor it names and on no unresolved path:
//!
//! ```
//! let _ = core::mem::size_of::<kestrike::host::HostGate>();
//! let _ = core::mem::size_of::<kestrike::failover::reconcile::StandbyGate>();
//! ```
//!
//! The crate's `cfg` attribute stands ahead of this documentation, so a
//! target other than 64-bit Linux, on which this package does not depend on
//! `kestrike`, compiles none of the three blocks.

mod client;
mod clock;
mod config;
mod credentials;
mod dial;
mod dynamo;
#[cfg(test)]
mod fake_table;
#[cfg(test)]
mod loopback;
mod sign;
#[cfg(test)]
#[path = "store_record_tests.rs"]
mod store_record;
mod wire;

pub mod ec2;

pub use client::{Call, Client, Fault, Stage};
pub use clock::{Clock, SystemClock};
pub use config::{ASK, Config, DYNAMODB, EC2, MAX_DEADLINE, Service};
pub use credentials::{REFRESH_MARGIN, REFRESH_SPACING, REFRESH_WAIT, Role};
pub use dynamo::{CallFaults, Faults, OpenError, Table};
pub use sign::sha256_hex;
pub use wire::{Https, IDLE_AGE, Lost, LostAt, Reply, Request, Step, Wire};
