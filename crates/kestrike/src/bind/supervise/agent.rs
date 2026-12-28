//! The host agent of a supervisor's process: one agent and one report writer for the supervisor's life,
//! built behind the shell's one read (`keyed`), which seal the statuses the shell takes from its volume's
//! cell into a host report each status period and leave the latest seal in the report file (`report`).
//!
//! Invariants owned by this module:
//!
//! - ONE-AGENT: [`Sealer::new`] is called once in a supervision, with the host key and the verified
//!   assignment of the shell's one read. The heartbeat key, the probe key and the report writer's key derive
//!   from that host key and from no second read of it. The agent's host is the fleet host number of the
//!   store's one holder (`soak::store::HOST`), read with no store opened; its boot nonce and the writer's
//!   are drawn fresh; its start is stamped with the wall clock; its build identity is the running
//!   executable's; and its instance is the one the host shows of itself (`failover::report::shown_instance`),
//!   read once here, and none where the host shows none. The gate the agent's constructor takes is made by
//!   the one function of the binder's module file that calls that constructor, and nothing of this module
//!   holds or names it.
//! - LOCAL-ALONE: the agent is given the statuses the shell took from the volume's cell and nothing else: no
//!   sync, no heartbeat and no probe message, an untrusted detector clock and the unavailable host sample.
//!   Its detector bounds are valid constants ([`WATCH`]) that no peer exercises, since an agent with no sync
//!   tracks no host. So a report of this agent reads its detector 0 of 0, its producer gauge unavailable and
//!   its health bit healthy, and none of the three judges the host. Of a turn's outputs the shell reads the
//!   sealed report and the seal's refusal alone: it delivers no heartbeat, probe, message or repair demand,
//!   and the agent writes no ownership, durability or fencing state.
//! - TWO-TAKES: [`Sealer::turn`] takes the cell twice and stops at the first take that gives nothing, so
//!   both slots of the cell reach the agent in one turn, a status of an incarnation ahead of the final
//!   status that follows it. The shell is the cell's one taker, and a status reaches the agent by this take
//!   alone, so the agent's order of incarnations orders every status of the supervised volume.
//! - DUE-TURN: a call of [`Sealer::turn`] gives the agent a turn where its takes gave a status, or where
//!   the time has come that the agent's last turn named for its next work, a due seal among it
//!   (`Outputs::deadline` of `host::agent`), or where that turn named no time. Every other call returns
//!   behind its first take: the agent has nothing to read and nothing due. So a status is given to the agent
//!   in the call that took it and waits for no later turn, and the shell's turns between two of the agent's
//!   cost one take and one comparison.
//! - LATEST-INSTALLED: a turn that sealed a report installs its bytes as the report file of the state
//!   directory the supervisor's record holds (`report::install`). The period is the status period, one
//!   second, a lab host's working value. The file holds the latest seal alone: an entry stands in it only
//!   where a seal was due while the agent held the entry's status fresh and unreplaced, and no seal is made
//!   for a status's sake. A refused seal and a failed install are returned as an [`Unsealed`] for the shell
//!   to say, and change no later turn.

use std::fmt;
use std::io;
use std::num::NonZeroU64;
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::held_directory::HeldDirectory;
use super::keyed::Refused;
use super::report::install;
use crate::entropy::{nonce_from, os_entropy};
use crate::failover::arbiter::{ArbiterBounds, QUORUM_MIN};
use crate::failover::assignment::AuthenticatedAssignment;
use crate::failover::detect::DetectBounds;
use crate::failover::detect::host::WatchBounds;
use crate::failover::records::Host;
use crate::failover::report::{BuildIdentity, SealError, Writer, shown_instance};
use crate::host::agent::{Agent, Inputs, Keys, SELF_SUSPECT, Unbuilt};
use crate::host::duties::STATUS_US;
use crate::host::link::{Status, StatusCell};
use crate::host::time_namespace::Source;
use crate::soak::store::HOST;

/// The report period of the supervisor's agent: the status period (LATEST-INSTALLED).
const PERIOD: NonZeroU64 = NonZeroU64::new(STATUS_US).unwrap();

/// The detector bounds of the supervisor's agent (LOCAL-ALONE): a window of one status period, three
/// windows to a suspicion, and the least counts the two cores admit. The agent's constructor replaces the
/// self-suspicion threshold with its own, which the peer table's bound admits.
const WATCH: WatchBounds = WatchBounds {
    detect: DetectBounds {
        h: STATUS_US,
        d: 3,
        tau: 0,
        jitter: STATUS_US / 2,
        peer_grace: STATUS_US,
        exit_windows: 1,
        dwell: STATUS_US,
        hosts: SELF_SUSPECT,
    },
    arbiter: ArbiterBounds {
        h: STATUS_US,
        holder_grace: STATUS_US,
        k: QUORUM_MIN,
        rounds: 1,
        clock_age: STATUS_US,
        dwell: STATUS_US,
        hosts: SELF_SUSPECT,
    },
    shards: 1,
    per_tick: 1,
    self_suspect: SELF_SUSPECT,
};

/// What a turn of the agent left undone (LATEST-INSTALLED).
#[derive(Debug)]
pub(super) enum Unsealed {
    /// The writer refused the seal of a report that was due.
    Seal(SealError),
    /// The sealed report did not replace the report file, which holds what it held.
    Install(io::Error),
}

impl fmt::Display for Unsealed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Seal(refused) => write!(f, "the host report was not sealed: {refused:?}"),
            Self::Install(error) => write!(f, "the report file was not replaced: {error}"),
        }
    }
}

/// The wall clock in microseconds since the Unix epoch, and 0 for a clock that reads ahead of it.
fn wall_us() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_micros()).unwrap_or(u64::MAX)
    })
}

/// The supervisor's host agent with its report writer (ONE-AGENT).
pub(super) struct Sealer {
    agent: Agent,
    /// The time the agent's last turn named for its next work, and `None` ahead of its first turn and where
    /// that turn named none (DUE-TURN).
    due_us: Option<u64>,
}

impl Sealer {
    /// The agent of a supervisor whose one read returned `key` beside `assignment`, in the process whose time
    /// namespace `time` reads (ONE-AGENT).
    ///
    /// # Errors
    ///
    /// [`Refused::Nonce`] where the draw of the agent's boot nonce or of the writer's fails,
    /// [`Refused::TimeNamespace`] where the agent's constructor refuses the time namespace, and
    /// [`Refused::Watch`] where it builds no detector.
    pub(super) fn new(
        key: &[u8; 32],
        assignment: &AuthenticatedAssignment,
        time: &Source<'_>,
    ) -> Result<Self, Refused> {
        // The store's host number is a nonzero constant, which a case of the store holds.
        let own = Host::new(HOST).expect("nonzero host");
        let boot = nonce_from(os_entropy).map_err(|_| Refused::Nonce)?;
        let writer = Writer::new(own, key, PERIOD).map_err(|_| Refused::Nonce)?;
        let instance = shown_instance(&super::super::Host::system());
        let built = super::super::supervised_agent(
            assignment,
            time,
            (own, boot, wall_us()),
            (WATCH, Keys::of(key)),
            (writer, BuildIdentity::running(), instance),
        );
        match built {
            Ok(agent) => Ok(Self {
                agent,
                due_us: None,
            }),
            Err(Unbuilt::TimeNamespace(_)) => Err(Refused::TimeNamespace),
            Err(Unbuilt::Watch(_)) => Err(Refused::Watch),
        }
    }

    /// One turn of the shell for its agent at `now_us`, a reading of the boot clock: the two takes of `cell`
    /// (TWO-TAKES) and, where they gave a status or the agent has work due (DUE-TURN), the agent's turn over
    /// what they gave and the install of a report the turn sealed as the report file of `state`
    /// (LATEST-INSTALLED).
    ///
    /// # Errors
    ///
    /// [`Unsealed::Seal`] for a due seal the writer refused, and [`Unsealed::Install`] for a sealed report
    /// that did not replace the file.
    pub(super) fn turn(
        &mut self,
        cell: &StatusCell,
        state: &HeldDirectory,
        now_us: u64,
    ) -> Result<(), Unsealed> {
        let first = cell.take();
        if first.is_none() && self.due_us.is_some_and(|due_us| now_us < due_us) {
            return Ok(());
        }
        let second = first.and_then(|_| cell.take());
        let taken: Vec<Status> = first.into_iter().chain(second).collect();
        let inputs = Inputs {
            statuses: &taken,
            wall_us: wall_us(),
            ..Inputs::NONE
        };
        let turned = self.agent.turn(now_us, inputs);
        self.due_us = turned.deadline;
        if let Some(refused) = turned.seal_refused {
            return Err(Unsealed::Seal(refused));
        }
        match turned.report {
            Some(report) => install(state, &report).map_err(Unsealed::Install),
            None => Ok(()),
        }
    }
}
