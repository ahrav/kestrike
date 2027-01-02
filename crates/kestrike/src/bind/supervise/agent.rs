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
//!   NOT KEPT in a lab build whose configuration states a zone link: there the agent's host is the host
//!   number of that setting (LINKED), under which its heartbeats, its votes and its report's writer stand
//!   (`zone_tests::the_standby_s_agent_nominates_a_killed_owner_on_two_votes_and_its_child_s_takeover_stops_at_the_fence_check`,
//!   whose line names each voter by the number its setting states).
//! - LOCAL-ALONE: the agent receives the value the shell took from the volume's cell (COUNT-ONCE), the cell's
//!   answer to `StatusCell::unstarted`, the shell's
//!   notice of a child whose statuses it does not read (LATEST-INSTALLED) and the volume's count of recovery
//!   attempts (ATTEMPTS-SINCE-BOOT), and no more: no
//!   sync, no heartbeat and no probe message, an untrusted detector clock and the unavailable host sample.
//!   Its detector bounds are valid constants ([`WATCH`]) that no peer exercises, since an agent with no sync
//!   tracks no host. So a report of this agent reads its detector 0 of 0, its producer gauge unavailable and
//!   its health bit healthy, and none of the three judges the host. Of a turn's outputs the shell reads the
//!   sealed report, the seal's refusal, the time of the agent's next work (DUE-TURN) and the messages for
//!   the local processes, which it delivers to the running child of their volume
//!   (MESSAGES-TO-THE-RUNNING-CHILD of `shell`): it delivers no heartbeat, probe or repair demand, and
//!   the agent writes no ownership, durability or fencing state. An agent that hears no other host keeps
//!   no nomination and no peer read time, so its turns give back no message of its own: the shell's
//!   delivery carries what an agent with a sync gives.
//!   NOT KEPT in a lab build whose configuration states a zone link: there the agent receives beside it the
//!   heartbeats and the probe messages of the other hosts of its zone, from its one port, the zone's shard
//!   records with the directory of the peers file, from the syncs' worker, and a trusted clock at each turn
//!   whose reading by the supervision's provider says so; its detector runs under the setting's bounds and
//!   tracks the hosts the records name, and its turns give back heartbeats, probe messages and, for a
//!   standby whose owner it holds for lost, a nomination (LINKED, CLOCK-SHOWN; the case ONE-AGENT names).
//! - LINKED: under a supervision that states a zone link (`host::zone_link`), the agent is the host of that
//!   setting's number and takes part in its zone. Its detector runs under the setting's bounds. Each call of
//!   [`Sealer::turn`] takes what the agent's one port holds (`port`) and the newest reading of the syncs'
//!   worker (`syncs`), as it takes the cell's statuses, and hands the agent the heartbeats, the probe
//!   messages and, where the reading is one, the sync: the zone's shard records and the directory of the
//!   peers file (`peers`). It sends each heartbeat and each probe message the turn gave back to the address
//!   the listing of the last accepted sync states for its host, the start's own reading ahead of the first,
//!   and to no host that listing lacks. A reading that is no sync and a sync the agent refused hand the
//!   agent nothing and are said in one line, once until a sync is accepted: the agent goes on by its last
//!   sync for as long as its own rule on a sync gap allows (`Gaps` of `host::agent`). The port and the
//!   worker never hold the turn: a take of either returns what stands. Nothing the agent hears or misses
//!   ends a process: the shell starts and ends its child by the child's own ends, and a host that hears no
//!   peer and reads no store serves on for as long as its child does.
//! - CLOCK-SHOWN: a linked agent's turn states its clock trusted only where the supervision handed a clock
//!   provider and that provider's reading of the turn says trusted (`PhysicalClock::read`); the sample is
//!   dated at the turn. With no provider, and at each reading that says untrusted, the turn states the clock
//!   untrusted, under which the agent casts no DEAD vote and nominates nobody (`Watch::trusts` of
//!   `failover::detect::host`). An agent with no link states it untrusted at every turn.
//! - LINK-KEPT-OR-NO-START: a supervision that states a zone link starts its first child only behind the
//!   agent's construction under the link, the peers file's admission for the setting's host, a listing that
//!   states for that host an address of the setting's port, the bind of that address and the start of the
//!   syncs' worker ([`Sealer::linked`]). Where one of them fails the supervision ends with the [`Unlinked`]
//!   of that step and no child was started: a host that states a link runs under it or not at all, so no
//!   reader takes a host that stands alone for one that takes part.
//! - LOSS-LEARNED: at the turn in which the agent first sends a nomination to its local standby, the sealer
//!   leaves one line for the shell to say (`learned_line`): the owner's host, the shard, the generation, the
//!   owner and the attempt of the tenure the nomination targets, each DEAD vote the detector counted with its
//!   prober and that prober's partition, the age of the owner's last admitted heartbeat or `none`, the time
//!   of the turn whose tick published the nomination, the turn's time on the boot clock and on the wall
//!   clock, and `concluded=lost-by-votes`. The line is said once for a nomination, by its first send: the
//!   sends of later windows add none, and a nomination a case's plant gives says none. It states what this
//!   agent concluded from its own silence count and the votes, and no fact about the owner's host.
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
//!   NOT KEPT in a lab build whose configuration states a zone link: there each turn of the shell also takes
//!   the port and the syncs' place, a datagram or a reading gives the agent a turn as a status does, and the
//!   turn sends the heartbeats the agent gave back to the hosts its listing states (LINKED;
//!   `zone_tests::an_owner_that_is_whole_holds_and_nobody_is_nominated`, in which each host hears the others).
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
//!   NOT KEPT in a lab build whose configuration states a zone link: there the agent is given a sync, and a
//!   sync that lists no record of the volume's shard, or one at or past the held restart's target that does
//!   not name this host owner of the volume at the target or one attempt above it, ends the latch, and a
//!   final held status that arrives under such a sync sets none; a sync never ends the latch while the
//!   shard's record is older than the restart's read or names this host owner of the volume so, and a later
//!   child, the restart grace, the emptied record and the agent's end it as they do with no sync
//!   (HELD-RESTART-LATCH of `host::agent`;
//!   `host::agent::tests::the_held_restart_latch_clears_on_each_of_its_four_events_and_takes_no_late_final_status`,
//!   a case of the agent: no case of a supervision under a link holds a held restart's entry to its sync).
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
use std::net::SocketAddrV4;
use std::num::NonZeroU64;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::super::held_directory::HeldDirectory;
use super::keyed::Refused;
use super::peers::{Peers, Unadmitted};
use super::port::Port;
use super::record::Record;
use super::report::install;
use super::syncs::{Sync, Syncs, ZoneRecords};
use crate::entropy::{nonce_from, os_entropy};
use crate::failover::arbiter::{ArbiterBounds, Clock, QUORUM_MIN};
use crate::failover::assignment::AuthenticatedAssignment;
use crate::failover::detect::DetectBounds;
use crate::failover::detect::host::WatchBounds;
use crate::failover::detect::{Failure, Liveness};
use crate::failover::records::{Host, VolumeId};
#[cfg(test)]
use crate::failover::report::Phase;
use crate::failover::report::{BuildIdentity, SealError, Writer, shown_instance};
use crate::host::agent::{Agent, Inputs, Keys, Learned, SELF_SUSPECT, Synced, Unbuilt};
use crate::host::duties::STATUS_US;
use crate::host::link::{Inbound, Incarnation, Status, StatusCell};
use crate::host::time_namespace::Source;
use crate::host::zone_link::ZoneLink;
use crate::net::ownership::Shard;
use crate::soak::store::HOST;
use crate::storage::portable::{PhysicalClock, Trust};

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
    given: Vec<(VolumeId, Option<Incarnation>, Inbound)>,
    /// The agent's part in its zone, where the supervision states a zone link (LINKED).
    zone: Option<Zone>,
    /// The lines the agent's turns left for the shell to say, until it takes them ([`Sealer::said`]).
    said: Vec<String>,
    /// Where the sealer is the agent of a host with no owner (`alone`): what it last said of each tracked
    /// host's reading (HEARD-SAID of `alone`). Such a sealer installs no report.
    alone: Option<Vec<(Host, String)>>,
}

/// What a linked agent holds beside the agent itself (LINKED).
struct Zone {
    /// This host's number in the zone's directory.
    own: Host,
    port: Port,
    syncs: Syncs,
    /// The clock provider the supervision handed, and `None` where it handed none (CLOCK-SHOWN).
    clock: Option<Box<dyn PhysicalClock>>,
    /// The listing of the last sync the agent accepted, from which a turn takes each host's address; the
    /// start's own reading ahead of the first.
    peers: Peers,
    /// What the shell last said of a reading that was no sync or of a sync the agent refused, until a sync is
    /// accepted: the same text is said once.
    failing: Option<String>,
}

/// Why a supervision that states a zone link starts no child (LINK-KEPT-OR-NO-START).
#[derive(Debug)]
pub enum Unlinked {
    /// The shell's one read or the agent's construction refused, by the class's word (CLASS-NAMED of
    /// `keyed`).
    Agent(String),
    /// The peers file of the state directory is refused, the partition rule among its refusals.
    Peers(Unadmitted),
    /// The peers file lists no host of the setting's number.
    Absent(Host),
    /// The port at the address the peers file states for this host did not bind.
    Port(SocketAddrV4, io::Error),
    /// The peers file states this address for this host, whose port is another than the setting's.
    Listed(SocketAddrV4),
    /// The state directory's descriptor for the syncs' worker, or that worker's thread, was not made.
    Syncs(io::Error),
    /// The zone's records did not read at the start of a host's agent alone.
    Records(io::ErrorKind),
    /// The record of this shard names the host of an agent alone as its owner or its standby.
    Named(Shard),
}

impl fmt::Display for Unlinked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the zone link is not kept: ")?;
        match self {
            Self::Agent(class) => write!(f, "agent none: {class}"),
            Self::Peers(refused) => write!(f, "the peers file is refused: {refused:?}"),
            Self::Absent(host) => write!(f, "the peers file lists no host {}", host.get()),
            Self::Port(address, error) => write!(f, "the port at {address} did not bind: {error}"),
            Self::Listed(address) => write!(
                f,
                "the peers file states {address} for this host, and the setting states another port"
            ),
            Self::Syncs(error) => write!(f, "the syncs' thread did not start: {error}"),
            Self::Records(kind) => write!(f, "the zone's records did not read: {kind}"),
            Self::Named(shard) => write!(
                f,
                "the record of shard {} names this host as owner or standby, and a host that runs its \
                 agent alone is neither",
                shard.get()
            ),
        }
    }
}

impl std::error::Error for Unlinked {}

/// The line a linked supervision says of a listing that stands below the partitions a zone needs
/// (BELOW-SAID of `peers`), at its start and behind each sync that brings such a listing of another version.
pub(super) const BELOW: &str = "PARTITIONS: the peers file stands below the partitions a zone needs (four \
    with two hosts or more in each, or three with three or more): the loss of one host more can leave a \
    standby without its quorum, and no run under this listing shows a zone that a user is given";

/// The line of one nomination's first send (LOSS-LEARNED), without the shell's prefix.
fn learned_line(learned: &Learned, now_us: u64, wall_us: u64) -> String {
    let Learned {
        shard,
        target,
        votes,
        heartbeat_age_us,
        published_at_us,
    } = learned;
    let votes: Vec<String> = (votes.iter())
        .map(|(prober, partition)| format!("{}@{}", prober.get(), partition.0))
        .collect();
    let age = heartbeat_age_us.map_or("none".to_owned(), |age_us| age_us.to_string());
    format!(
        "loss-learned host={owner} shard={} generation={} owner={owner} attempts={} votes={} \
         heartbeat_age_us={age} published_at_us={published_at_us} at_us={now_us} wall_us={wall_us} \
         concluded=lost-by-votes",
        shard.get(),
        target.generation.get(),
        target.attempts,
        votes.join(","),
        owner = target.owner.get(),
    )
}

#[cfg(test)]
thread_local! {
    /// The restart grace a case gives the agents built on the calling thread, in the place of the product's.
    pub(super) static GRACE_US: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// The messages a case has the agents of the calling thread give back: each is given once, for the
    /// volume of the first status in phase `Standby` that a turn of such an agent takes, as an agent with a
    /// sync addresses a nomination to the process whose status shows it standing by.
    pub(super) static GIVES: std::cell::RefCell<Vec<Inbound>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// The wrong agent a control has the sealers of the calling thread be, and `None` for none.
    pub(super) static PLANTED: std::cell::Cell<Option<Planted>> = const { std::cell::Cell::new(None) };
    /// The line of a loss learned that a sealer under [`Planted::SaysEachSend`] said last.
    static LAST_LEARNED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// A wrong agent that a control plants ([`PLANTED`]).
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Planted {
    /// The agent's turn is handed no heartbeat, no probe message and no sync, whatever the port and the
    /// syncs hold, as the agent of a supervision with no link is.
    HearsNothing,
    /// The line of a loss learned is said at each send of its nomination, and not at the first alone.
    SaysEachSend,
}

/// The lines of one turn under the control's plant [`Planted::SaysEachSend`]: `lines` where the turn
/// stated a loss, which the plant keeps, and the kept line once more where the turn sent a nomination again
/// (`resent`). Every other sealer's lines are `lines`.
#[cfg(test)]
fn each_send(lines: Vec<String>, resent: bool) -> Vec<String> {
    if PLANTED.get() != Some(Planted::SaysEachSend) {
        return lines;
    }
    LAST_LEARNED.with_borrow_mut(|last| match lines.last() {
        Some(line) => {
            *last = Some(line.clone());
            lines
        }
        None if resent => last.clone().into_iter().collect(),
        None => lines,
    })
}

impl Sealer {
    /// The agent of a supervisor whose one read returned `key` beside `assignment`, in the process whose time
    /// namespace `time` reads (ONE-AGENT). Under `link`, a zone link, the agent is the host of that setting's
    /// number and its detector runs under the setting's bounds (LINKED); [`Sealer::linked`] then gives it its
    /// port, its syncs and its clock.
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
        link: Option<&ZoneLink>,
    ) -> Result<Self, Refused> {
        // The store's host number is a nonzero constant, which a case of the store holds.
        let alone = (Host::new(HOST).expect("nonzero host"), WATCH);
        let (own, watch) = link.map_or(alone, |link| (link.host(), link.watch()));
        let boot = nonce_from(os_entropy).map_err(|_| Refused::Nonce)?;
        let writer = Writer::new(own, key, PERIOD).map_err(|_| Refused::Nonce)?;
        let instance = shown_instance(&super::super::Host::system());
        let built = super::super::supervised_agent(
            assignment,
            time,
            (own, boot, wall_us()),
            (watch, Keys::of(key)),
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
                zone: None,
                said: Vec::new(),
                alone: None,
            }),
            Err(Unbuilt::TimeNamespace(_)) => Err(Refused::TimeNamespace),
            Err(Unbuilt::Watch(_)) => Err(Refused::Watch),
        }
    }

    /// Gives an agent built under `link` its part in its zone (LINKED): the listing of the peers file of
    /// `state`, read once here, the port at the address that listing states for the setting's host, the
    /// syncs' worker over `state` and `records`, and `clock`, the provider the agent's turns read
    /// (CLOCK-SHOWN).
    ///
    /// # Errors
    ///
    /// The [`Unlinked`] of the step that failed (LINK-KEPT-OR-NO-START). Nothing of the agent was sent or
    /// received by then.
    pub(super) fn linked(
        mut self,
        link: &ZoneLink,
        state: &HeldDirectory,
        clock: Option<Box<dyn PhysicalClock>>,
        records: Box<dyn ZoneRecords>,
    ) -> Result<Self, Unlinked> {
        let own = link.host();
        let peers = Peers::read(state, own).map_err(Unlinked::Peers)?;
        let address = peers.address(own).ok_or(Unlinked::Absent(own))?;
        if address.port() != link.port() {
            return Err(Unlinked::Listed(address));
        }
        let port = Port::bind(address).map_err(|error| Unlinked::Port(address, error))?;
        let held = state.try_clone().map_err(Unlinked::Syncs)?;
        let period = Duration::from_micros(link.sync_us());
        let syncs = Syncs::start(held, own, records, period).map_err(Unlinked::Syncs)?;
        self.zone = Some(Zone {
            own,
            port,
            syncs,
            clock,
            peers,
            failing: None,
        });
        Ok(self)
    }

    /// Takes the lines the agent's turns left for the shell to say since the last call, in their order:
    /// each reading that was no sync and each sync the agent refused, once until a sync is accepted
    /// (LINKED), and the line of each nomination's first send (LOSS-LEARNED).
    pub(super) fn said(&mut self) -> Vec<String> {
        std::mem::take(&mut self.said)
    }

    /// Whether the listing a linked agent holds stands below the partitions a zone needs (BELOW-SAID of
    /// `peers`).
    pub(super) fn below(&self) -> bool {
        self.zone.as_ref().is_some_and(|zone| zone.peers.below())
    }

    /// Makes the sealer the agent of a host with no owner: its turns install no report and leave one line
    /// for each change of what the detector reads of a host it tracks (`alone`).
    pub(super) fn alone(mut self) -> Self {
        self.alone = Some(Vec::new());
        self
    }

    /// The partition the listing a linked agent holds states for its own host.
    pub(super) fn partition(&self) -> Option<u32> {
        let zone = self.zone.as_ref()?;
        let mut hosts = zone.peers.directory().zone_hosts();
        let own = hosts.find(|entry| entry.host == zone.own)?;
        Some(own.placement.partition.0)
    }

    /// Leaves one line for each host the detector tracks whose reading at `now_us` differs from the one
    /// last said of it: its liveness at its last window close, and whether a healthy heartbeat of the
    /// last window and jitter stands behind it.
    fn heard(&mut self, now_us: u64) {
        let Some(last) = &mut self.alone else {
            return;
        };
        let watch = self.agent.watch();
        for &(host, _) in watch.placement() {
            let Some(liveness) = watch.liveness(host) else {
                continue;
            };
            let reading = match liveness {
                Liveness::Alive => "alive",
                Liveness::Unknown => "unknown",
                Liveness::Dead(suspicion) => match suspicion.failure {
                    Failure::Silent => "dead-silent",
                    Failure::Gray => "dead-gray",
                    Failure::Declared => "dead-declared",
                },
            };
            let reading = format!("reading={reading} heard={}", watch.hears(host, now_us));
            match last.iter_mut().find(|(said, _)| *said == host) {
                Some((_, said)) if *said == reading => continue,
                Some((_, said)) => said.clone_from(&reading),
                None => last.push((host, reading.clone())),
            }
            self.said
                .push(format!("hears host={} {reading}", host.get()));
        }
    }

    /// The line a linked supervision says at its start: the values its agent runs under, each as the
    /// detector holds it, the listing it read and whether the supervision handed a clock provider.
    pub(super) fn in_force(&self, link: &ZoneLink, shown: bool) -> String {
        let watch = link.watch();
        let (detect, arbiter) = (&watch.detect, &watch.arbiter);
        let zone = self.zone.as_ref();
        let address = zone.and_then(|zone| zone.port.address().ok());
        let address = address.map_or("none".to_owned(), |address| address.to_string());
        let listed = zone.map_or(0, |zone| zone.peers.directory().zone_hosts().count());
        let version = zone.map_or(0, |zone| zone.peers.directory().version());
        let sync = watch
            .sync
            .unwrap_or(crate::failover::detect::host::SyncBounds { period: 0, late: 0 });
        format!(
            "zone link in force: host={} address={address} peers_version={version} hosts={listed} \
             window_us={} jitter_us={} suspicion={} clock_error_us={} peer_grace_us={} exit_windows={} \
             dwell_us={} holder_grace_us={} quorum={} rounds={} clock_age_us={} self_suspect={} \
             self_suspect_dwell_us={} sync_us={} sync_late_us={} silent_us={} clock={}",
            link.host().get(),
            detect.h,
            detect.jitter,
            detect.d,
            detect.tau,
            detect.peer_grace,
            detect.exit_windows,
            detect.dwell,
            arbiter.holder_grace,
            arbiter.k,
            arbiter.rounds,
            arbiter.clock_age,
            SELF_SUSPECT,
            arbiter.dwell,
            sync.period,
            sync.late,
            link.silent_us(),
            if shown { "shown" } else { "none" },
        )
    }

    /// Notes that the child that runs as `incarnation` of `volume` wrote a frame the shell refused for its link
    /// version. The next call of [`Sealer::turn`] gives the agent the notice (`Inputs::unread` of
    /// `host::agent`), whatever else that call finds.
    pub(super) fn unread(&mut self, volume: VolumeId, incarnation: Incarnation) {
        self.unread.push((volume, incarnation));
    }

    /// Takes the messages the agent's turns gave back since the last call, each with the volume of the
    /// local process the agent addressed it to, in the order it gave them (LOCAL-ALONE). A nomination stands
    /// with the incarnation of the status the agent addressed it by (`Outputs::addressed` of `host::agent`):
    /// it was made while that incarnation showed itself standing by, and the shell gives it to no other
    /// (MESSAGES-TO-THE-RUNNING-CHILD of `shell`).
    pub(super) fn given(&mut self) -> Vec<(VolumeId, Option<Incarnation>, Inbound)> {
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
        // LINKED: what the port and the syncs hold is taken in every call, as the cell's statuses are.
        let arrived = self.zone.as_mut().map(|zone| zone.port.take());
        let arrived = arrived.unwrap_or_default();
        let read = self.zone.as_ref().and_then(|zone| zone.syncs.take());
        let idle = takes.iter().flatten().all(Option::is_none)
            && self.unread.is_empty()
            && arrived.is_empty()
            && read.is_none();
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
        let heartbeats: Vec<&[u8]> = arrived.heartbeats.iter().map(Vec::as_slice).collect();
        let probes: Vec<&[u8]> = (arrived.probes.iter())
            .map(|message| &message[..])
            .collect();
        let (sync, unsynced) = match read {
            Some(Ok(sync)) => (Some(sync), None),
            Some(Err(unsynced)) => (None, Some(unsynced.to_string())),
            None => (None, None),
        };
        // A control plants an agent that is handed nothing of its zone.
        #[cfg(test)]
        let (heartbeats, probes, sync) = match PLANTED.get() {
            Some(Planted::HearsNothing) => (Vec::new(), Vec::new(), None),
            _ => (heartbeats, probes, sync),
        };
        let wall_us = wall_us();
        let inputs = Inputs {
            statuses: &taken,
            wall_us,
            other_version_statuses: refused.fold(0, u64::saturating_add),
            unstarted_owners: Some(unstarted.sum()),
            unread: &unread,
            attempts: &attempts,
            heartbeats: &heartbeats,
            probes: &probes,
            sync: sync.as_ref().map(|sync| Synced {
                records: &sync.records,
                directory: sync.peers.directory(),
            }),
            clock: (self.zone.as_mut()).map_or(Clock::Untrusted, |zone| zone.shown(now_us)),
            ..Inputs::NONE
        };
        let turned = self.agent.turn(now_us, inputs);
        self.due_us = turned.deadline;
        #[cfg(test)]
        let resent = turned.learned.is_empty()
            && (turned.messages.iter()).any(|(_, message)| matches!(message, Inbound::Nominate(_)));
        let mut addressed = turned.addressed.iter().copied();
        let given = turned.messages.into_iter().map(|(volume, message)| {
            let row = match message {
                Inbound::Nominate(_) => addressed.next(),
                _ => None,
            };
            (volume, row, message)
        });
        self.given.extend(given);
        if let Some(zone) = &mut self.zone {
            let refused = (turned.synced == Some(false)).then(|| {
                let refusal = turned.refused.first();
                format!("the agent refused a sync: {refusal:?}")
            });
            let said = zone.synced(
                sync.filter(|_| turned.synced == Some(true)),
                unsynced.or(refused),
            );
            self.said.extend(said);
            for (host, bytes) in &turned.heartbeats {
                zone.send(*host, bytes);
            }
            for (host, bytes) in &turned.probes {
                zone.send(*host, bytes);
            }
            let lines =
                (turned.learned.iter()).map(|learned| learned_line(learned, now_us, wall_us));
            let lines: Vec<String> = lines.collect();
            // A control plants a sealer that says the line at each send.
            #[cfg(test)]
            let lines = each_send(lines, resent);
            self.said.extend(lines);
        }
        self.heard(now_us);
        if self.alone.is_some() {
            return Ok(());
        }
        #[cfg(test)]
        if let Some(standing) = (taken.iter()).find(|status| status.phase == Phase::Standby) {
            let planted = GIVES.take().into_iter();
            (self.given).extend(
                planted.map(|message| (standing.volume, Some(standing.incarnation), message)),
            );
        }
        let sealed = match (turned.seal_refused, turned.report) {
            (Some(refused), _) => Err(Unsealed::Seal(refused)),
            (None, Some(report)) => install(record.state(), &report).map_err(Unsealed::Install),
            (None, None) => return Ok(()),
        };
        let repeated = std::mem::replace(&mut self.failed, sealed.is_err());
        if repeated { Ok(()) } else { sealed }
    }
}

impl Zone {
    /// The clock trust of a turn at `now_us` (CLOCK-SHOWN): trusted, sampled at that turn, where the
    /// supervision handed a provider and its reading of this turn says trusted, and untrusted otherwise.
    fn shown(&mut self, now_us: u64) -> Clock {
        let trust = self.clock.as_mut().map(|clock| clock.read().trust);
        match trust {
            Some(Trust::Trusted) => Clock::Trusted { sampled_at: now_us },
            Some(Trust::Untrusted(_)) | None => Clock::Untrusted,
        }
    }

    /// Keeps the listing of `accepted`, a sync the agent took, for the turns' addresses, and returns the
    /// lines to say: of a listing of another version than the kept one that stands below the partitions a
    /// zone needs ([`BELOW`]), and of `failed`, a reading that was no sync or a sync the agent refused, its
    /// text where it differs from the one last said. An accepted sync ends the run of failures.
    fn synced(&mut self, accepted: Option<Sync>, failed: Option<String>) -> Vec<String> {
        let mut said = Vec::new();
        if let Some(sync) = accepted {
            let changed = sync.peers.directory().version() != self.peers.directory().version();
            if changed && sync.peers.below() {
                said.push(BELOW.to_owned());
            }
            self.peers = sync.peers;
            self.failing = None;
        }
        if let Some(failed) = failed.filter(|text| self.failing.as_ref() != Some(text)) {
            self.failing = Some(failed.clone());
            said.push(failed);
        }
        said
    }

    /// Sends `bytes` to the agent of `host` at the address the kept listing states, and sends nothing for a
    /// host it does not list or for this host.
    fn send(&self, host: Host, bytes: &[u8]) {
        if let Some(address) = self.peers.address(host).filter(|_| host != self.own) {
            self.port.send(address, bytes);
        }
    }
}
