//! The supervision of the fleet's owner processes. Each host holds one supervisor core a volume
//! ([`host::supervise::Core`](crate::host::supervise::Core)) with its keeper
//! ([`Unpublished`](crate::host::supervise::Unpublished)), and every incarnation of a host's process for a cell
//! takes its start from that core: the fleet asks the core with a tick where its queue runs the incarnation, and
//! stamps the run the start carried on each status it builds for the process. The core's clock is the round queue.
//! A cell's log ([`Supervised`]) keeps what its supervisors and incarnations did, in order, and
//! [`starting_order`] judges it.
//!
//! Invariants:
//!
//! - ONE-END-A-START: a supervisor holds the handle of the child its core's last start gave ([`Child`]) and
//!   gives the core that child's end through one constructor call, in `Fleet::end_child`, which takes the handle:
//!   one end for each start, naming the incarnation the handle carries.
//! - NUMBERED-BY-THE-CORE: the run of a process is the incarnation of its supervisor's child. No status of the
//!   fleet carries another number, but under the two plants that break the order
//!   (`Plant::EarlyStart`, `Plant::ReusedIncarnation`).

use crate::failover::records::Host;
use crate::failover::report::{Ended, Phase};
use crate::host::link::{Incarnation, Run};

/// One entry of a cell's supervision log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Supervised {
    /// An incarnation of `host`'s process took its `Starting` status's place in its link's cell, and the link
    /// side took the status: the run and the phase the status carried, and the store requests and reservation
    /// commands the volume counted between the incarnation's start and that take.
    Starting {
        host: Host,
        run: Run,
        phase: Phase,
        requests: u64,
        commands: usize,
    },
    /// The role read and the sequence of the incarnation of `host`'s process that publishes as `run` returned.
    Recovered { host: Host, run: Run },
    /// The core of `host`'s supervisor answered a tick with the start of `incarnation`, behind an end labelled
    /// `ended`.
    Start {
        host: Host,
        incarnation: Incarnation,
        ended: Option<Ended>,
    },
    /// The supervisor of `host` gave its core the end of `incarnation` under `label`, with a final status left
    /// unpublished where `unpublished` reads true.
    End {
        host: Host,
        incarnation: Incarnation,
        label: Option<Ended>,
        unpublished: bool,
    },
    /// The hand-over of the final status of `incarnation` on `host` closed: published where `published` reads
    /// true, and abandoned otherwise.
    HandedOver {
        host: Host,
        incarnation: Incarnation,
        published: bool,
    },
}

/// The tries of an incarnation's `Starting` publication and of each hand-over of a final status, the supervisor's
/// own count.
pub(super) const HAND_OVER_TRIES: std::num::NonZeroU32 =
    std::num::NonZeroU32::new(crate::host::supervise::PUBLISH_TRIES).unwrap();
