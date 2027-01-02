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
//!   holds or names it. The agent and its report are one state directory's: the host number, the shard and
//!   the key are that directory's lab store's, so two state directories on one host give two writer boots
//!   of one host number, each under its own directory's key and with its own volume's statuses, and
//!   neither report is the whole host's.
//! - LOCAL-ALONE: the agent receives the value the shell took from the volume's cell (COUNT-ONCE), the cell's
//!   answer to `StatusCell::unstarted`, the shell's
//!   notice of a child whose statuses it does not read (LATEST-INSTALLED) and the volume's count of recovery
//!   attempts (ATTEMPTS-SINCE-BOOT), and no more: no
//!   sync, no heartbeat and no probe message, an untrusted detector clock and the unavailable host sample.
//!   Its detector bounds are valid constants ([`WATCH`]) that no peer exercises, since an agent with no sync
//!   tracks no host. So a report of this agent reads its detector 0 of 0, its producer gauge unavailable and
//!   its health bit healthy, and none of the three judges the host. Of a turn's outputs the shell reads the
//!   sealed report, the seal's refusal and the time of the agent's next work (DUE-TURN) alone: it delivers
//!   no heartbeat, probe, message or repair demand,
//!   and the agent writes no ownership, durability or fencing state.
//!   NOT KEPT for one output since the inbox pipe: the shell reads a turn's messages for the local
//!   processes as well, and it writes each to the inbox pipe of the running child of its volume
//!   (MESSAGES-TO-THE-RUNNING-CHILD of `shell`). The case
//!   `a_nomination_the_agent_gave_back_reaches_the_inbox_of_the_running_child_by_the_supervisor_s_pipe`
//!   holds it. An agent that hears no other host keeps no nomination and no peer read time, so its turns
//!   give back no message of its own: the delivery carries what an agent with a sync gives.
//! - TWO-TAKES: [`Sealer::turn`] takes the cell twice and stops at the first take that gives nothing, so
//!   both slots of the cell can reach the agent in one turn (`StatusCell::take` says when they do), a status
//!   of an incarnation ahead of the final status that follows it. The shell is the cell's one taker, and a
//!   status reaches the agent by this take alone, so the agent's order of incarnations orders every status
//!   of the supervised volume.
//! - COUNT-ONCE: the turn that builds the agent's inputs takes the cell's count of the status frames the
//!   shell refused for their link version (`StatusCell::take_other_version`) and hands it over. The take
//!   empties the count, so the agent sums each such frame once, and a report states the sum since its
//!   writer's boot. A call that returns behind its first take leaves the count in the cell for the next
//!   turn that builds inputs, and a count handed where no seal is due stands in the next report.
//! - DUE-TURN: a call of [`Sealer::turn`] gives the agent a turn where its takes gave a status, where a
//!   notice of a child whose statuses the shell does not read stands ([`Sealer::unread`]), or where
//!   the time has come that the agent's last turn named for its next work, a due seal among it
//!   (`Outputs::deadline` of `host::agent`), or where that turn named no time. Every other call returns
//!   behind its first take: the agent has nothing to read and nothing due. So a status is given to the agent
//!   in the call that took it and waits for no later turn, and the shell's turns between two of the agent's
//!   cost one take, one test of the notice and one comparison. The agent dates a status's publication from
//!   its own previous turn,
//!   which this rule aims to keep within a status period and which a stalled turn of the shell can put
//!   further back. For a status its child published behind that turn, the ages a heartbeat would carry read
//!   older than they are, the safe side. A frame that stood in the pipe across that turn, as behind a turn
//!   that took its bounded reads, reads younger. No heartbeat leaves this agent (LOCAL-ALONE).
//! - LATEST-INSTALLED: a turn that sealed a report installs its bytes as the report file of the state
//!   directory the supervisor's record holds (`report::install`). The period is the status period, one
//!   second, a lab host's working value. The file holds the latest seal alone, and no seal is made for a
//!   status's sake: an entry stands in it only where a seal was due while the agent held the entry's status
//!   fresh and unreplaced, held it latched, kept it as the final status of an incarnation that ended held
//!   ahead of a tenure (`Agent::held_short` of `host::agent`), or
//!   kept it as a tenure's last status one of whose counts that `Agent::kept_counts` of `host::agent` names
//!   stands above what a sealed report carried for that tenure. The agent keeps such a final
//!   status apart from its volume's row, through a successor's `Starting` status that names no tenure,
//!   until a sealed report carried its entry, whether or not that report was installed, until a later
//!   final status of that kind or a tenure's kept last status of the volume replaces it, until a later
//!   status of the volume names a tenure, or until it is older than the restart grace from its receipt,
//!   whichever comes first: its entry can stand in no report, and in more than one while the row also
//!   holds the status fresh. A tenure's kept last status stands apart from its volume's row too, and in
//!   the next sealed report its entry takes the row's place, where the row by then holds the successor's
//!   status. The agent keeps it from the turn on which a status of another tenure or incarnation took the
//!   row, and not from its receipt: until a sealed report carried an entry of its tenure, until a later
//!   kept last status of the volume replaces it, until the agent is told that the volume's record was
//!   erased (`Agent::erased`), or until it is older than the restart grace from that turn, whichever comes
//!   first. A later status of the volume that names a tenure leaves it in place, and so does a later
//!   final status, whose own entry waits for the report behind the one that carries the kept last status.
//!   This agent is given no sync, so its latch keeps every final
//!   held status (HELD-RESTART-LATCH of `host::agent`), and each seal carries that status's entry outside
//!   the freshness rule: for as long as the agent has no evidence of a later child and its record does not
//!   read emptied (ERASED-ON-RESET), and for up to the
//!   restart grace behind the first such evidence where a later child leaves the latch. That evidence is a
//!   successor's `Starting` status labelled `held`, or the first frame of a successor that the shell refused
//!   for its link version: the shell counts and drops each such frame (COUNT-ONCE), builds no status of it,
//!   and tells the agent of the first one of each child by the volume and the running incarnation
//!   ([`Sealer::unread`]). Neither a later `Starting` status labelled `held` nor a later frame starts the
//!   grace again. So a child whose every frame is refused leaves its predecessor's held entry in the reports
//!   for the grace at most, beside a count of refused statuses that rises, and each report behind it carries
//!   no entry of the volume until the agent takes a status with one. A refused seal and a failed install are
//!   returned as an [`Unsealed`] for the shell to say, once: for the first such turn behind the agent's
//!   construction or behind an install that succeeded, and for none behind it until an install has
//!   succeeded. The once is counted at the return and not at the line's acceptance: where the shell's
//!   error stream refuses that line, the failure is said no more until an install has succeeded. A failure
//!   changes no later turn: the next due seal is made and installed as every other.
//! - ERASED-ON-RESET: a `reset` runs under the owner lock, which stands free between two children of a
//!   supervisor that runs, and takes no lock of the supervisor. It erases the store and then empties the
//!   supervisor's record in place. Each call of [`Sealer::turn`] that gives the agent a turn first asks
//!   the record whether it reads shorter than the shell's own appends left it (`Record::emptied`,
//!   EMPTYING-TOLD of `record`), and where it does, the agent drops what it holds of the record's volume
//!   from the statuses it took: the volume's row, its latch with the grace that runs on it and what it
//!   kept of an ended incarnation or tenure for a later report (`Agent::erased` of `host::agent`). The
//!   turn's own takes are then received as every turn's. Every seal is made in such a call, so no report
//!   that a turn seals behind its reading of an emptied record carries an entry of a status the agent
//!   took ahead of that reading. What is the writer boot's and the processes' stays: the agent's order of
//!   incarnations, its baselines and progress totals, its counts of refused frames and the boot's count of
//!   recovery attempts (ATTEMPTS-SINCE-BOOT). The owner lock orders a child's work on the store and the
//!   reset: a child takes the lock inside its start, ahead of its first read of the store, and holds it
//!   until that function returns, ahead of the run's last lines, or to its process's end (`started` of
//!   the owner binary's `run`), and the reset holds it for its whole length, so no reset runs while a
//!   child holds the store. The lock does not order when the shell reads a status from its child's pipe
//!   or gives one to its agent. Four limits stand. A report that a turn sealed ahead of the emptying
//!   stays in the report file until the next seal that installs, which a shell that stands still, a seal
//!   that is refused and an install that fails each put off; the reset leaves the report file. A status
//!   that reaches the agent only behind the emptying is received as the new cycle's and can latch until
//!   the next child reports, whenever its child wrote it: a status that the shell reads from the pipe
//!   behind the reset, one that the shell published to the cell ahead of the reset and that a turn takes
//!   ahead of its question to the record, and a final status whose hand-over was pending. A record that
//!   held no byte at its emptying tells nothing, and the agent keeps what it holds; where the record's
//!   file was renamed away or replaced under its name, the supervisor's descriptor still reads the old
//!   file and reads no file under the name, so a reset that empties a new file under the name is missed.
//!   And the sign is the record's and not the store's: a cut of the record's file that leaves it shorter
//!   than the supervisor's own count at the supervisor's next reading of its length reads as the sign,
//!   whatever made the cut, a rotation that copies and truncates among them; two cuts between two
//!   readings read as one sign, a cut that another hand filled again up to the count reads as none, and
//!   what the agent drops at the sign is not restored by the next status.
//! - ATTEMPTS-SINCE-BOOT: a report counts a volume's recovery attempts since its writer's boot
//!   (`Recovery::attempts` of `failover::report`), and an owner process counts its own incarnation's. This
//!   agent's writer lives through the supervision's children, so the sealer sums the highest counts of the
//!   volume's incarnations, saturating, apart from the statuses that said them, which reach the agent as
//!   they came. It gives the agent the sum in every turn that builds its inputs, a turn with no status among
//!   them (`Inputs::attempts` of `host::agent`), and a seal lays the sum into each entry of the volume that
//!   says a count: a fresh, a latched and a retained status's alike. An entry that says no count keeps none.
//!   So no report of one writer boot says a lower count than a report sealed before it. A count is taken
//!   only from a status the agent takes and whose entry a seal can carry (`Agent::takes` of `host::agent`):
//!   a status the agent's receipt drops, as a late one of an earlier incarnation or of an earlier tenure or
//!   as a sample whose progress counts fell, and a status whose entry the agent refuses or that does not
//!   encode under the status's phase and exit label, moves no count, so the boot's count is the sum,
//!   over the incarnations the agent took a status of, of the highest count the agent took. The sum is a
//!   lower bound of what the children attempted: an attempt of a child that ended ahead of a
//!   status that reported it, or whose status the cell replaced or refused, is not counted.

use std::fmt;
use std::io;
use std::num::NonZeroU64;
use std::time::{SystemTime, UNIX_EPOCH};

use super::keyed::Refused;
use super::record::Record;
use super::report::install;
use crate::entropy::{nonce_from, os_entropy};
use crate::failover::arbiter::{ArbiterBounds, QUORUM_MIN};
use crate::failover::assignment::AuthenticatedAssignment;
use crate::failover::detect::DetectBounds;
use crate::failover::detect::host::WatchBounds;
use crate::failover::records::{Host, VolumeId};
#[cfg(test)]
use crate::failover::report::Phase;
use crate::failover::report::{BuildIdentity, SealError, Writer, shown_instance};
use crate::host::agent::{Agent, Inputs, Keys, SELF_SUSPECT, Unbuilt};
use crate::host::duties::STATUS_US;
use crate::host::link::{Inbound, Incarnation, Status, StatusCell};
use crate::host::time_namespace::Source;
use crate::net::ownership::Shard;
use crate::soak::store::HOST;

/// The report period of the supervisor's agent: the status period (LATEST-INSTALLED).
const PERIOD: NonZeroU64 = NonZeroU64::new(STATUS_US).unwrap();

/// The detector bounds of the supervisor's agent (LOCAL-ALONE): a window of one status period, three
/// windows to a suspicion, and the least counts the two cores admit. The agent's constructor replaces the
/// self-suspicion threshold with its own, which the peer table's bound admits. No turn hands the agent a sync, so
/// it states no sync period.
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
    sync: None,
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

/// The recovery attempts of the supervised volume as the writer's boot counts them (ATTEMPTS-SINCE-BOOT),
/// kept apart from the statuses that said them.
#[derive(Clone, Copy, Default)]
struct Attempts {
    /// The newest incarnation whose status carried a count, with the highest count it carried.
    newest: Option<(Incarnation, u32)>,
    /// The sum of the highest counts of the incarnations ahead of `newest`.
    earlier: u32,
    /// The shard and the volume of the last status counted.
    of: Option<(Shard, VolumeId)>,
}

impl Attempts {
    /// Counts what `status` says, where `agent` takes the status and a seal can carry its entry
    /// (`Agent::takes`), the entry says a count and the status names no earlier incarnation than the newest
    /// one counted. Every other status moves neither an incarnation's highest count nor the sum.
    fn count(&mut self, agent: &Agent, status: &Status) {
        if !agent.takes(status) {
            return;
        }
        let Some(mut count) = status.entry.and_then(|entry| entry.recovery.attempts) else {
            return;
        };
        match self.newest {
            Some((newest, _)) if status.incarnation < newest => return,
            Some((newest, last)) if status.incarnation > newest => {
                self.earlier = self.earlier.saturating_add(last);
            }
            // A lower sample of the newest incarnation does not lower its count.
            Some((_, last)) => count = count.max(last),
            None => {}
        }
        self.newest = Some((status.incarnation, count));
        self.of = Some((status.shard, status.volume));
    }

    /// The boot's count, saturating: the sum of the counted incarnations' highest counts, which no later
    /// status lowers. `None` ahead of the first counted status.
    fn total(&self) -> Option<(Shard, VolumeId, u32)> {
        let ((shard, volume), (_, highest)) = self.of.zip(self.newest)?;
        Some((shard, volume, self.earlier.saturating_add(highest)))
    }
}

/// The supervisor's host agent with its report writer (ONE-AGENT).
pub(super) struct Sealer {
    agent: Agent,
    attempts: Vec<Attempts>,
    /// The time the agent's last turn named for its next work, and `None` ahead of its first turn and where
    /// that turn named none (DUE-TURN).
    due_us: Option<u64>,
    /// Whether the last seal that fell due was refused or its report not installed (LATEST-INSTALLED).
    failed: bool,
    /// The supervised volume with the running child's incarnation, from the shell's first refusal of a frame
    /// of that child for its link version until a turn of the agent took it.
    unread: Vec<(VolumeId, Incarnation)>,
    /// The messages the agent's turns gave back for its local processes, each with its volume, until the
    /// shell takes them ([`Sealer::given`]).
    given: Vec<(VolumeId, Inbound)>,
}

#[cfg(test)]
thread_local! {
    /// The restart grace a case gives the agents built on the calling thread, in the place of the product's.
    pub(super) static GRACE_US: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// What a case has the agents of the calling thread give back, each entry once ([`Gives`]).
    pub(super) static GIVES: std::cell::RefCell<Vec<Gives>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The messages a case plants in a turn's own output, ahead of the step that hands a turn's messages on, and
/// the turn that gives them.
#[cfg(test)]
#[derive(Debug)]
pub(super) enum Gives {
    /// The first turn that takes a status in phase `Standby`, for that status's volume: as an agent with a
    /// sync addresses a nomination to the process whose status shows it standing by.
    AtStandby(Vec<Inbound>),
    /// As [`Gives::AtStandby`], with the messages made from the reading the turn was given, as the agent
    /// mints a nomination's `until_us` from its turn's reading: a witness of this entry is valid at the
    /// reading of the turn that gives it, whenever that turn comes.
    AtStandbyFrom(fn(u64) -> Vec<Inbound>),
    /// The next turn, whatever it takes, for this volume: as an agent addresses a message by a row it still
    /// holds of a process.
    Next(VolumeId, Vec<Inbound>),
}

/// The entries of [`GIVES`] that turns of this process's agents have given, for a case's script to wait on.
#[cfg(test)]
pub(super) static GIVEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `turned` with what the cases planted for a turn at `now_us` that took `taken` ([`Gives`]): every entry
/// for the next turn, and the first entry for a standby status where the turn took one.
#[cfg(test)]
fn planted(
    mut turned: crate::host::agent::Outputs,
    taken: &[Status],
    now_us: u64,
) -> crate::host::agent::Outputs {
    let standing = (taken.iter()).find(|status| status.phase == Phase::Standby);
    let mut awaited = standing.map(|standing| standing.volume);
    GIVES.with_borrow_mut(|gives| {
        for entry in std::mem::take(gives) {
            let (volume, messages) = match (entry, awaited.take()) {
                (Gives::Next(volume, messages), standing) => {
                    awaited = standing;
                    (volume, messages)
                }
                (Gives::AtStandby(messages), Some(volume)) => (volume, messages),
                (Gives::AtStandbyFrom(made), Some(volume)) => (volume, made(now_us)),
                (kept, None) => {
                    gives.push(kept);
                    continue;
                }
            };
            let messages = messages.into_iter().map(|message| (volume, message));
            turned.messages.extend(messages);
            GIVEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    turned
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
        #[cfg(test)]
        let built = built.map(|mut agent| {
            if let Some(grace_us) = GRACE_US.get() {
                agent.set_restart_grace(grace_us);
            }
            agent
        });
        match built {
            Ok(agent) => Ok(Self {
                agent,
                attempts: Vec::new(),
                due_us: None,
                failed: false,
                unread: Vec::new(),
                given: Vec::new(),
            }),
            Err(Unbuilt::TimeNamespace(_)) => Err(Refused::TimeNamespace),
            Err(Unbuilt::Watch(_)) => Err(Refused::Watch),
        }
    }

    /// Notes that the child that runs as `incarnation` of `volume` wrote a frame the shell refused for its link
    /// version. The next call of [`Sealer::turn`] gives the agent the notice (`Inputs::unread` of
    /// `host::agent`), whatever else that call finds.
    pub(super) fn unread(&mut self, volume: VolumeId, incarnation: Incarnation) {
        self.unread.push((volume, incarnation));
    }

    /// Takes the messages the agent's turns gave back since the last call, each with the volume of the
    /// local process the agent addressed it to, in the order it gave them (LOCAL-ALONE).
    pub(super) fn given(&mut self) -> Vec<(VolumeId, Inbound)> {
        std::mem::take(&mut self.given)
    }

    /// One turn of the shell for its agent at `now_us`, a reading of the boot clock: the two takes of `cell`
    /// (TWO-TAKES) and, where they gave a status, a notice of [`Sealer::unread`] stands or the agent has work
    /// due (DUE-TURN), the question to `record` whether it was emptied, with the agent's drop of the
    /// volume's statuses where it was (ERASED-ON-RESET), the agent's turn over what the takes gave, the
    /// notice and the cell's count (COUNT-ONCE, ATTEMPTS-SINCE-BOOT), and the install of a report the turn
    /// sealed as the report file of the record's state directory (LATEST-INSTALLED). The messages the
    /// agent's turn gave back for its local processes stand for [`Sealer::given`], each with its volume.
    ///
    /// # Errors
    ///
    /// [`Unsealed::Seal`] for a due seal the writer refused, and [`Unsealed::Install`] for a sealed report
    /// that did not replace the file, each for the first such turn behind the construction or behind an
    /// install that succeeded (LATEST-INSTALLED).
    pub(super) fn turn(
        &mut self,
        cells: &[(VolumeId, &StatusCell)],
        record: &mut Record,
        now_us: u64,
    ) -> Result<(), Unsealed> {
        self.attempts.resize(cells.len(), Attempts::default());
        let twice = |(_, cell): &(VolumeId, &StatusCell)| {
            let first = cell.take();
            [first, first.and_then(|_| cell.take())]
        };
        let takes: Vec<[Option<Status>; 2]> = cells.iter().map(twice).collect();
        let idle = takes.iter().flatten().all(Option::is_none) && self.unread.is_empty();
        // A message a case planted for the next turn makes that turn the agent's.
        #[cfg(test)]
        let idle = idle
            && GIVES
                .with_borrow(|gives| !gives.iter().any(|entry| matches!(entry, Gives::Next(..))));
        if idle && self.due_us.is_some_and(|due_us| now_us < due_us) {
            return Ok(());
        }
        if record.emptied() {
            cells
                .iter()
                .for_each(|(volume, _)| self.agent.erased(*volume));
        }
        let mut taken: Vec<Status> = Vec::new();
        for (takes, attempts) in takes.iter().zip(&mut self.attempts) {
            for status in takes.iter().flatten() {
                attempts.count(&self.agent, status);
                taken.push(*status);
            }
        }
        let unread = std::mem::take(&mut self.unread);
        let attempts: Vec<_> = self.attempts.iter().filter_map(Attempts::total).collect();
        let refused = cells.iter().map(|(_, cell)| cell.take_other_version());
        let unstarted = cells.iter().map(|(_, cell)| u64::from(cell.unstarted()));
        let inputs = Inputs {
            statuses: &taken,
            wall_us: wall_us(),
            other_version_statuses: refused.fold(0, u64::saturating_add),
            unstarted_owners: Some(unstarted.sum()),
            unread: &unread,
            attempts: &attempts,
            ..Inputs::NONE
        };
        let turned = self.agent.turn(now_us, inputs);
        #[cfg(test)]
        let turned = planted(turned, &taken, now_us);
        self.due_us = turned.deadline;
        self.given.extend(turned.messages);
        let sealed = match (turned.seal_refused, turned.report) {
            (Some(refused), _) => Err(Unsealed::Seal(refused)),
            (None, Some(report)) => install(record.state(), &report).map_err(Unsealed::Install),
            (None, None) => return Ok(()),
        };
        let repeated = std::mem::replace(&mut self.failed, sealed.is_err());
        if repeated { Ok(()) } else { sealed }
    }
}
