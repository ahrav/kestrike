//! The owner-process incarnations of the restart, takeover and successive cells. A restart cell ([`Cell`]) crashes H3
//! and faults the store requests of its owner process while it restarts s3: an outage, latency, a bump whose reply is
//! unknown and whose write committed or was lost, a store-kill arm, or a step-1 record read that is unavailable after
//! the role read passed. A takeover cell ([`Takeover`]) crashes H0 and
//! faults H5's takeover of H0's third shard the same ways. Each run of a host's owner process for a shard, a restart
//! or a takeover, sends its store requests through the host's owner actor ([`owner_actor`]), and [`RestartLog`] holds
//! one [`Incarnation`] for each run: the requests it sent by key, the reservation commands it logged and how it
//! ended. `oracles::restart_verdict`, `oracles::takeover_verdict` and `oracles::successive_verdict` judge that log.

use crate::failover::records::{Record, ShardRecord};
use crate::failover::report::{RecoveryCheck, RecoveryRefusal, RecoveryStatus, StoreClass};
use crate::failover::retire::Target;
use crate::oracle::Tenure;
use crate::storage::store::sim::{Arm, Armed, Sent, Shared};
use crate::storage::store::{Item, Key, Outcome, Store, StoreError, Unavailable, Write};

use super::Fleet;

/// The rounds H3 stays down in a restart cell before it returns and restarts s3.
pub(crate) const DOWN_ROUNDS: u64 = 2;
/// The rounds the store outage of a takeover cell lasts. H3's takeovers of H0's other two shards load beside H5's
/// first periods, and the fleet's host loop then sweeps their recoveries, which turns the fleet and runs no standby
/// period: on roots 1 to 6 H5's periods run from round 5 to round 21 and again from round 86. The outage lasts past
/// that sweep, so H5's periods meet it again before its heal. It heals in a round H5's standby runs no period (they
/// skip each fifth round), so the first takeover after the heal runs one round after it.
pub(crate) const TAKEOVER_OUTAGE_ROUNDS: u64 = 118;
/// The first store actor id of the hosts' owner processes, past the hosts', the reconcilers' and the serving duties'
/// actors.
pub(crate) const OWNER_ACTORS: u32 = 1 << 17;

/// The store actor of `member`'s owner process: every restart and takeover of that host counts its requests under
/// it, whatever shard it runs for.
pub(crate) fn owner_actor(member: usize) -> u32 {
    OWNER_ACTORS + member as u32
}

/// The store fault of a restart cell, on the requests of H3's owner process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cell {
    /// Every request fails for `degraded::FAULT_ROUNDS` rounds.
    Outage,
    /// Each request is charged `degraded::LATENCY_ROUNDS` rounds for `degraded::FAULT_ROUNDS` rounds.
    Latency,
    /// Each write's reply is unknown for `degraded::FAULT_ROUNDS` rounds, and the write applies when `commit` holds.
    Unknown { commit: bool },
    /// Store-kill arm: the store acknowledges the restart's bump at the next version and does not apply it, inside
    /// a window whose other writes are lost with unknown replies.
    LostWrite,
    /// Store-kill arm: the restart's first shard-record read returns the record's version before the last.
    StaleCurrentRead,
    /// The restart's role read passes and its step-1 shard-record read is unavailable (`Arm::Unavailable` on the
    /// second shard-record read of the owner process): `host::recover` refuses with `Check::Records`, and the fleet
    /// reruns the process.
    RecordReadFails,
}

impl Cell {
    /// The store window the cell's script fires over its owner actor, `None` for the two cells whose fault is their
    /// arm alone.
    pub(crate) fn window(self) -> Option<super::faults::Action> {
        use super::faults::Action;
        match self {
            Self::Outage => Some(Action::Outage),
            Self::Latency => Some(Action::Latency(super::degraded::LATENCY_ROUNDS)),
            Self::Unknown { commit } => Some(Action::Unknown { commit }),
            Self::LostWrite => Some(Action::Unknown { commit: false }),
            Self::StaleCurrentRead | Self::RecordReadFails => None,
        }
    }

    pub(crate) const ALL: [Self; 7] = [
        Self::Outage,
        Self::Latency,
        Self::Unknown { commit: true },
        Self::Unknown { commit: false },
        Self::LostWrite,
        Self::StaleCurrentRead,
        Self::RecordReadFails,
    ];

    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Outage => 0,
            Self::Latency => 1,
            Self::Unknown { commit: true } => 2,
            Self::Unknown { commit: false } => 3,
            Self::LostWrite => 4,
            Self::StaleCurrentRead => 5,
            Self::RecordReadFails => 6,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Outage => "restart-outage",
            Self::Latency => "restart-latency",
            Self::Unknown { commit: true } => "restart-unknown-committed",
            Self::Unknown { commit: false } => "restart-unknown-lost",
            Self::LostWrite => "restart-lost-write",
            Self::StaleCurrentRead => "restart-stale-current-read",
            Self::RecordReadFails => "restart-record-read-fails",
        }
    }

    /// The store-kill arm of the cell, which makes its run hostile.
    pub(crate) fn arm(self) -> Option<Arm> {
        match self {
            Self::LostWrite => Some(Arm::LostWrite),
            Self::StaleCurrentRead => Some(Arm::StaleCurrentRead),
            _ => None,
        }
    }

    /// Whether the cell's script fires a store window over H3's owner process ([`Cell::window`]).
    pub(crate) fn windowed(self) -> bool {
        self.window().is_some()
    }
}

/// The store fault of a takeover cell, on the requests of H5's owner process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Takeover {
    /// Every request fails for [`TAKEOVER_OUTAGE_ROUNDS`] rounds from the round the second takeover of H0's shards
    /// acquired its tenure, which precedes H5's first period.
    Outage,
    /// Each request is charged `degraded::LATENCY_ROUNDS` rounds for `degraded::FAULT_ROUNDS` rounds from the same
    /// round.
    Latency,
    /// The reply of the takeover's compare-and-swap is unknown, and the write applies when `commit` holds.
    Unknown { commit: bool },
}

impl Takeover {
    /// The rounds the cell's store window lasts.
    pub(crate) fn rounds(self) -> u64 {
        match self {
            Self::Outage => TAKEOVER_OUTAGE_ROUNDS,
            _ => super::degraded::FAULT_ROUNDS,
        }
    }

    /// The store window the cell's script fires over its taker's owner actor, `None` for the cells whose fault is
    /// an arm.
    pub(crate) fn window(self) -> Option<super::faults::Action> {
        use super::faults::Action;
        match self {
            Self::Outage => Some(Action::Outage),
            Self::Latency => Some(Action::Latency(super::degraded::LATENCY_ROUNDS)),
            Self::Unknown { .. } => None,
        }
    }

    pub(crate) const ALL: [Self; 4] = [
        Self::Outage,
        Self::Latency,
        Self::Unknown { commit: true },
        Self::Unknown { commit: false },
    ];

    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Outage => 0,
            Self::Latency => 1,
            Self::Unknown { commit: true } => 2,
            Self::Unknown { commit: false } => 3,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Outage => "takeover-outage",
            Self::Latency => "takeover-latency",
            Self::Unknown { commit: true } => "takeover-cas-unknown-committed",
            Self::Unknown { commit: false } => "takeover-cas-unknown-lost",
        }
    }
}

/// How an incarnation ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ending {
    /// The incarnation returned `tenure` and its bring-up opened a session. `charged` is the rounds a latency window
    /// charged the incarnation's requests, and `deferred` the rounds the fleet turned between the incarnation's start
    /// and the bring-up's, which is `charged` or more in a legal run.
    Tenure {
        tenure: Tenure,
        charged: u64,
        deferred: u64,
    },
    /// The role read failed with a store error of class `store`, before `host::recover` ran.
    Unread { store: StoreClass },
    /// `host::recover` ended at an exit with no tenure: the check and the store class its refusal reports, and for an
    /// `Exit::Held` the tenure of its recovery target.
    Refused {
        check: Option<RecoveryCheck>,
        store: Option<StoreClass>,
        held: Option<Tenure>,
    },
    /// The role read returned `Role::Standby`: the record names the host standby under another owner, and the
    /// process waits for a nomination.
    Waits,
    /// The role read returned a waiting role other than `Role::Standby`, which is `Role::Unnamed`, and the process
    /// waits as an unnamed host.
    Unnamed,
    /// The incarnation acquired a tenure whose bring-up did not open a session.
    Unopened,
    /// The incarnation acquired a tenure under a shard record that named another owner, and the fleet dropped it
    /// unserved.
    Discarded,
}

impl Ending {
    /// The store class of the failed read or of the refusal that ended the incarnation.
    pub(crate) fn store(&self) -> Option<StoreClass> {
        match self {
            Self::Unread { store } => Some(*store),
            Self::Refused { store, .. } => *store,
            Self::Tenure { .. }
            | Self::Waits
            | Self::Unnamed
            | Self::Unopened
            | Self::Discarded => None,
        }
    }

    /// Whether the incarnation ended at a bump whose reply was unknown.
    pub(crate) fn unknown_bump(&self) -> bool {
        matches!(
            self,
            Self::Refused {
                check: Some(RecoveryCheck::Bump),
                store: Some(StoreClass::Unknown),
                ..
            }
        )
    }
}

/// One run of a host's owner process for a shard in a restart, takeover or successive cell: whether it ran as a
/// takeover, the round since the hosts started at which it began, its shard and host, `from`, the shard record's
/// attempt count before the run, the requests the owner actor sent on each key during it, the reservation commands the
/// volume's table logged during it, and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Incarnation {
    pub(crate) takeover: bool,
    pub(crate) round: u64,
    pub(crate) shard: u32,
    pub(crate) host: u64,
    /// The store actor the incarnation's requests went through (`owner_actor`).
    pub(crate) actor: u32,
    /// The volume of the shard's placement and the shard record's coverage page count before the incarnation.
    pub(crate) volume: crate::failover::records::VolumeId,
    pub(crate) pages: u16,
    pub(crate) from: u32,
    /// The shard record's attempt count after the run, read from the store as `from` is read before it.
    pub(crate) to: u32,
    /// The target of the tenure the run's recovery returned, read from the tenure before its bring-up or its drop:
    /// `Some` for a run that ended [`Ending::Tenure`], [`Ending::Unopened`] or [`Ending::Discarded`].
    pub(crate) returned: Option<Target>,
    /// The target the run's role read returned with `Role::Standby`, for a run that ended [`Ending::Waits`].
    pub(crate) standby: Option<Target>,
    /// The shard record the first reply to the run's own read of its shard's record carried, as the store returned
    /// it to the run's client above every fault layer and before the client's own checks: a reply the client then
    /// refuses, as a regressed read's is, is kept. `None` when no read of that record returned one, as when the
    /// store stopped every such read.
    pub(crate) replied: Option<ShardRecord>,
    /// The store version of the reply `replied` holds, as the store returned it with that reply; `None` with
    /// `replied`.
    pub(crate) replied_version: Option<u64>,
    /// The store version at which the run's last write of its shard's record committed, as the store's reply to
    /// that write carried it; `None` when the store acknowledged no such write as committed.
    pub(crate) wrote_version: Option<u64>,
    pub(crate) sent: Vec<(Key, Sent)>,
    pub(crate) commands: Vec<&'static str>,
    pub(crate) ending: Ending,
}

/// The owner-process incarnations of a run, restarts and takeovers, in the order they ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RestartLog {
    pub(crate) incarnations: Vec<Incarnation>,
    pub(crate) boots: Vec<u64>,
    /// Each owner actor's requests on each key over the whole run, read from the store double's `ActorFaults` as the
    /// report is built ([`Fleet::restart_totals`]). The incarnations' `sent` are differences of the same counts taken
    /// around each run of an owner process, so the two agree when every request of an owner actor lies inside a
    /// logged incarnation.
    pub(crate) totals: Vec<((u32, Key), Sent)>,
    pub(crate) last_dispatch: u64,
}

/// The recovery check and the store class a restart's report names for `refusal`.
pub(crate) fn class_of(refusal: RecoveryRefusal) -> (Option<RecoveryCheck>, Option<StoreClass>) {
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(crate::failover::report::RecoveryKind::Restart, 0);
    status.refuse(refusal);
    let recovery = status.recovery(0);
    (recovery.check, recovery.store)
}

/// A reach of the shared store that gives one request a store arm: `arm` holds a key, whether the request is a
/// write, and the arm. The first `pass` requests of that key and kind pass, and the next one takes the arm. Every
/// other request passes.
pub(crate) struct OnKey {
    pub(crate) inner: Shared,
    pub(crate) arm: Option<(Key, bool, Arm)>,
    pub(crate) pass: u32,
}

impl OnKey {
    fn request<T>(
        &mut self,
        (key, write): (&Key, bool),
        request: impl FnOnce(&mut Shared) -> T,
    ) -> T {
        let taken = self.arm.filter(|(of, kind, _)| of == key && *kind == write);
        let Some((_, _, arm)) = taken else {
            return request(&mut self.inner);
        };
        if self.pass > 0 {
            self.pass -= 1;
            return request(&mut self.inner);
        }
        self.arm = None;
        let before = self.inner.arm_next(arm);
        let reply = request(&mut self.inner);
        self.inner.disarm(before);
        reply
    }
}

impl Store for OnKey {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.request((key, false), |inner| inner.read(key))
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.request((key, true), |inner| inner.write(key, write))
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

impl Armed for OnKey {
    fn arm_next(&mut self, arm: Arm) -> usize {
        self.inner.arm_next(arm)
    }

    fn disarm(&mut self, before: usize) {
        self.inner.disarm(before);
    }
}

/// The store of a host's owner process ([`Fleet::owner_store`]).
pub(super) type OwnerStore = super::owners::Returning<
    crate::storage::store::sim::Faulted<crate::storage::store::sim::Faulted<OnKey>>,
>;

/// What [`Fleet::restart_start`] samples as an incarnation begins.
pub(super) struct Start {
    takeover: bool,
    member: usize,
    round: u64,
    sent: Vec<(Key, Sent)>,
    commands: usize,
    from: u32,
    pages: u16,
}

/// An incarnation whose process returned, before its ending is logged: its requests and commands since its start,
/// `logged`, the length of the reservation log at that start, `to`, the shard record's attempt count at its return,
/// the target its process returned with an acquired tenure (`returned`) or with a standby role (`standby`), and the
/// shard record the first reply to its read of that record carried (`replied`) with that reply's store version
/// (`replied_version`), and the store version its write of that record committed at (`wrote_version`).
pub(super) struct Closed {
    takeover: bool,
    member: usize,
    round: u64,
    from: u32,
    to: u32,
    returned: Option<Target>,
    standby: Option<Target>,
    replied: Option<ShardRecord>,
    replied_version: Option<u64>,
    wrote_version: Option<u64>,
    pages: u16,
    sent: Vec<(Key, Sent)>,
    logged: usize,
    commands: Vec<&'static str>,
}

impl Closed {
    /// Keeps the target of the tenure the incarnation's recovery or takeover returned.
    pub(super) fn returned(self, target: Target) -> Self {
        Self {
            returned: Some(target),
            ..self
        }
    }

    /// Keeps what `incarnation` returned: the target of an acquired tenure, or the target of a standby role.
    pub(super) fn of(self, incarnation: &super::owners::Incarnation<'_>) -> Self {
        use super::owners::Incarnation;
        match incarnation {
            Incarnation::Tenure(tenure, ..) => self.returned(tenure.target()),
            Incarnation::Waits(crate::host::Role::Standby { target }) => Self {
                standby: Some(*target),
                ..self
            },
            _ => self,
        }
    }
}

impl Fleet<'_> {
    /// Whether the run logs its owner-process incarnations: a restart, takeover or successive cell.
    pub(super) fn restarting(&self) -> bool {
        let scenario = self.config.scenario;
        let cells = [
            scenario.restart_cell().is_some(),
            scenario.takeover_cell().is_some(),
        ];
        cells.contains(&true) || scenario.successive_cell().is_some()
    }

    /// The store client of `member`'s owner process for cell `at`: [`Fleet::owner_store`] over the host's watermark
    /// log.
    pub(super) fn owner_client(
        &mut self,
        member: usize,
        at: usize,
    ) -> crate::storage::store::Client<OwnerStore, crate::storage::store::sim::MemLog> {
        let store = self.owner_store(member, at);
        crate::storage::store::Client::open(store, self.hosts[member].log.clone())
            .expect("a host's store client")
    }

    /// The store of `member`'s owner process for cell `at`: its requests count under the member's owner actor and,
    /// outside that reach, under the host's index. The call takes the member's pending arm (`Faults::restart_arms`)
    /// and aims it at cell `at`'s shard record, so the first store opened for the member after the arm's episode
    /// carries it, whatever run opens it. An unavailable arm passes the first shard-record read, the role read of
    /// `host::survey`, and takes the second, the step-1 read of `host::recover`. Above both reaches,
    /// `owners::Returning` keeps in the fleet's owner replies the first value each read returned to the process.
    pub(super) fn owner_store(&mut self, member: usize, at: usize) -> OwnerStore {
        let ring = (
            self.cells[at].placement.shard.get(),
            self.topology.members[member].host.get(),
        );
        let aimed = self.config.scenario != super::hosts::Scenario::HeldRing
            || super::hosts::RING.contains(&ring);
        let pending = aimed
            .then(|| self.faults.restart_arms.remove(&member))
            .flatten();
        let arm = pending.map(|arm| {
            let key = Key::Shard(self.cells[at].placement.shard);
            let read = matches!(
                arm,
                Arm::StaleCurrentRead | Arm::StaleRead | Arm::Unavailable
            );
            (key, !read, arm)
        });
        let pass = u32::from(matches!(arm, Some((_, _, Arm::Unavailable))));
        let owner = crate::storage::store::sim::Faulted {
            inner: OnKey {
                inner: self.store.clone(),
                arm,
                pass,
            },
            actor: owner_actor(member),
            faults: self.faults.store.clone(),
        };
        // The host's reach stands outside the owner process's own: a store outage or window at the host's index
        // reaches its restarts and takeovers too, and one at the owner actor reaches them alone. A store arm at the
        // host's index reaches a request of theirs that the owner actor arms with nothing; where both arm one
        // request, the owner actor's arm applies and the host's is withdrawn untaken.
        let host = crate::storage::store::sim::Faulted {
            inner: owner,
            actor: member as u32,
            faults: self.faults.store.clone(),
        };
        super::owners::Returning {
            inner: host,
            returned: std::rc::Rc::clone(&self.owner_replies),
            written: std::rc::Rc::clone(&self.owner_writes),
        }
    }

    /// The whole-run requests of every host's owner actor by key, for [`RestartLog::totals`]; empty in a run that
    /// logs no incarnation.
    pub(super) fn restart_totals(&self) -> Vec<((u32, Key), Sent)> {
        if !self.restarting() {
            return Vec::new();
        }
        let faults = self.faults.store.borrow();
        let actors = (0..self.topology.members.len()).map(owner_actor);
        let sent = actors.flat_map(|actor| {
            let by_key = faults.sent_by(actor).into_iter();
            by_key.map(move |(key, sent)| ((actor, key), sent))
        });
        sent.filter(|(_, sent)| *sent != Sent::default()).collect()
    }

    /// Begins the log of an incarnation of `member`'s owner process for cell `at`, `None` outside a restart,
    /// takeover or successive cell. It clears the owner actor's latency charge, so the charge read after the
    /// incarnation is of its own requests, and the owner replies and committed writes, so those read after it are of
    /// its own reads and writes, and samples the actor's counts, the reservation log's length and the shard record's attempt and page counts.
    pub(super) fn restart_start(
        &mut self,
        (at, member): (usize, usize),
        takeover: bool,
    ) -> Option<Start> {
        if !self.restarting() {
            return None;
        }
        let mut faults = self.faults.store.borrow_mut();
        let _ = faults.charge(owner_actor(member));
        let sent = faults.sent_by(owner_actor(member));
        drop(faults);
        self.owner_replies.borrow_mut().clear();
        self.owner_writes.borrow_mut().clear();
        Some(Start {
            takeover,
            member,
            round: self.round - self.host_start,
            sent,
            commands: self.cells[at].world.reservation.borrow().log.len(),
            from: self.record_now(at).attempts,
            pages: self.record_now(at).pages.get(),
        })
    }

    /// The rounds since the incarnation of `closed` started, which a latency charge's deferral has turned the fleet by
    /// when its tenure's bring-up starts.
    pub(super) fn restart_waited(&self, closed: Option<&Closed>) -> u64 {
        closed.map_or(0, |closed| {
            (self.round - self.host_start).saturating_sub(closed.round)
        })
    }

    /// Takes the rounds a latency window charged the requests of the incarnation of `closed`, and clears them.
    pub(super) fn restart_charge(&self, closed: Option<&Closed>) -> u64 {
        let Some(closed) = closed else {
            return 0;
        };
        self.faults
            .store
            .borrow_mut()
            .charge(owner_actor(closed.member))
    }

    /// Closes the incarnation `start` began once its process returned: the shard record the first reply to its read
    /// of that record carried and the store version its write of that record committed at, read before the storm
    /// plants' reads; after those reads, the requests the owner actor
    /// sent and the reservation commands cell `at`'s table logged since the start, and the shard record's attempt
    /// count as the store holds it then.
    pub(super) fn restart_close(&mut self, at: usize, start: Option<Start>) -> Option<Closed> {
        let start = start?;
        let key = Key::Shard(self.cells[at].placement.shard);
        let replies = self.owner_replies.borrow();
        let reply = replies.get(&key).and_then(|item| {
            let record = ShardRecord::decode(&item.value).ok()?;
            Some((record, item.version.get()))
        });
        let (replied, replied_version) = reply.unzip();
        drop(replies);
        let wrote_version = (self.owner_writes.borrow().get(&key)).map(|version| version.get());
        self.restart_storm(at, start.member);
        let after = self
            .faults
            .store
            .borrow()
            .sent_by(owner_actor(start.member));
        let sent = after.into_iter().filter_map(|(key, sent)| {
            let earlier = start.sent.iter().find(|(of, _)| *of == key);
            let sent = sent.since(earlier.map_or_else(Sent::default, |(_, sent)| *sent));
            (sent != Sent::default()).then_some((key, sent))
        });
        let table = std::rc::Rc::clone(&self.cells[at].world.reservation);
        Some(Closed {
            takeover: start.takeover,
            member: start.member,
            round: start.round,
            from: start.from,
            to: self.record_now(at).attempts,
            returned: None,
            standby: None,
            replied,
            replied_version,
            wrote_version,
            pages: start.pages,
            sent: sent.collect(),
            logged: start.commands,
            commands: super::owners::commands_since(&table, start.commands),
        })
    }

    /// Logs the incarnation of `closed` with `ending`. Under the `DeviceAhead` plant an incarnation that ended
    /// refused or unread first logs one more Report on cell `at`'s reservation table, issued as the pair its device
    /// double issues its commands under (`Cell::local_of`), and then reads its commands again from that table, so
    /// the table is the one source of the Report in the incarnation's log.
    pub(super) fn restart_end(&mut self, at: usize, closed: Option<Closed>, ending: Ending) {
        let Some(mut closed) = closed else {
            return;
        };
        let member = closed.member;
        let refused = !matches!(
            ending,
            Ending::Tenure { .. }
                | Ending::Waits
                | Ending::Unnamed
                | Ending::Unopened
                | Ending::Discarded
        );
        if refused && self.config.planted(super::Plant::DeviceAhead) {
            let cell = &self.cells[at];
            let (pair, _) = (cell.local_of(member)).expect("the incarnation's local record");
            let table = std::rc::Rc::clone(&cell.world.reservation);
            let report = crate::storage::ReservationCommand::Report { not_before: 0 };
            {
                let mut table = table.borrow_mut();
                table.log.push(report);
                table.issuers.push(pair);
            }
            closed.commands = super::owners::commands_since(&table, closed.logged);
            self.planted = true;
        }
        let owner = self.topology.members[member].host;
        let incarnation = Incarnation {
            takeover: closed.takeover,
            round: closed.round,
            shard: self.cells[at].placement.shard.get(),
            host: owner.get(),
            actor: owner_actor(member),
            volume: self.cells[at].placement.volume,
            pages: closed.pages,
            from: closed.from,
            to: closed.to,
            returned: closed.returned,
            standby: closed.standby,
            replied: closed.replied,
            replied_version: closed.replied_version,
            wrote_version: closed.wrote_version,
            sent: closed.sent,
            commands: closed.commands,
            ending,
        };
        self.degraded.restarts.incarnations.push(incarnation);
    }

    /// Logs the incarnation of `closed`, whose tenure's bring-up on cell `at` started, as unopened, in the log's
    /// order of returns, with the rounds a latency window charged its requests and the rounds its bring-up waited.
    /// The caller queues that bring-up next ([`Fleet::queue_rise`]), which keys the incarnation's place in the log
    /// by the bring-up's tenure ([`Fleet::restart_queued`]).
    ///
    /// # Panics
    ///
    /// When the bring-up of the incarnation logged before this one was not queued.
    pub(super) fn restart_rising(
        &mut self,
        at: usize,
        closed: Option<Closed>,
        (charged, deferred): (u64, u64),
    ) {
        if closed.is_none() {
            return;
        }
        self.restart_end(at, closed, Ending::Unopened);
        let logged = self.degraded.restarts.incarnations.len() - 1;
        let unqueued = (self.restart_logged).replace((at, logged, charged, deferred));
        assert_eq!(unqueued, None, "a logged bring-up that was not queued");
    }

    /// Keys the incarnation [`Fleet::restart_rising`] logged for cell `at` since the last bring-up was queued, if
    /// one was, by `tenure`, the tenure of the bring-up that joined those in progress. With no tenure the bring-up
    /// ended before its first poll: the incarnation stays unopened as logged and keeps no place.
    ///
    /// # Panics
    ///
    /// When that incarnation was logged for another cell.
    pub(super) fn restart_queued(&mut self, at: usize, tenure: Option<Tenure>) {
        let Some((of, logged, charged, deferred)) = self.restart_logged.take() else {
            return;
        };
        assert_eq!(of, at, "the logged incarnation's bring-up is queued");
        if let Some(tenure) = tenure {
            (self.restart_rises).push(((at, tenure), logged, charged, deferred));
        }
    }

    /// Ends the logged incarnation whose bring-up of `tenure` on cell `at` ended: with that tenure when its
    /// session `opened`, and unopened as logged otherwise. The bring-up of a tenure no logged incarnation returned
    /// ends no incarnation.
    pub(super) fn restart_risen(&mut self, at: usize, tenure: Tenure, opened: bool) {
        let rises = &mut self.restart_rises;
        let Some(index) = rises.iter().position(|(of, ..)| *of == (at, tenure)) else {
            return;
        };
        let (_, logged, charged, deferred) = rises.remove(index);
        if opened {
            self.degraded.restarts.incarnations[logged].ending = Ending::Tenure {
                tenure,
                charged,
                deferred,
            };
        }
    }

    /// The ending of an incarnation whose `host::recover` returned `exit` with `refusal`.
    pub(super) fn refused_ending(
        exit: &crate::host::Exit,
        refusal: Option<RecoveryRefusal>,
    ) -> Ending {
        let (check, store) = refusal.map_or((None, None), class_of);
        let held = match exit {
            crate::host::Exit::Held { recovery } => Some(super::owners::tenure_at(*recovery)),
            _ => None,
        };
        Ending::Refused { check, store, held }
    }

    /// The ending of an incarnation that waits under `role`, the role its role read returned: `Waits` for
    /// `Role::Standby` and `Unnamed` for every other role.
    pub(super) fn waiting_ending(role: &crate::host::Role) -> Ending {
        match role {
            crate::host::Role::Standby { .. } => Ending::Waits,
            _ => Ending::Unnamed,
        }
    }

    /// The ending of an incarnation whose role read failed with `error`.
    pub(super) fn unread_ending(error: &StoreError) -> Ending {
        Ending::Unread {
            store: StoreClass::from(error),
        }
    }

    /// Turns the fleet `charged` rounds before the bring-up of the tenure an incarnation returned, so the bring-up
    /// waits the latency of the incarnation's requests. Under the `DeviceAhead` plant the bring-up starts at once.
    pub(super) fn restart_defer(&mut self, live: &mut super::Live<'_>, charged: u64) {
        if charged > 0 && self.config.planted(super::Plant::DeviceAhead) {
            self.planted = true;
            return;
        }
        for _ in 0..charged {
            self.turn(live);
        }
    }

    /// Logs the round at which the restarting host of a restart cell returned, for each return after its first boot.
    pub(super) fn restart_boot(&mut self, member: usize) {
        if self.config.scenario.restart_cell().is_some()
            && member == super::hosts::FAULTED
            && self.hosts[member].boot > 1
        {
            let since = self.round - self.host_start;
            self.degraded.restarts.boots.push(since);
        }
    }

    /// In a restart cell, `RestartLog::last_dispatch` records when the host loop last checked for a due rerun, in
    /// rounds since `host_start`.
    pub(super) fn restart_looked(&mut self) {
        if self.config.scenario.restart_cell().is_some() {
            self.degraded.restarts.last_dispatch = self.round - self.host_start;
        }
    }

    /// The request-storm and heal-burst plants of a restart, takeover or successive cell: an owner-process
    /// incarnation, a restart or a takeover, inside its host's store window, or in that window's first recovery
    /// window, reads its shard record [`STORM`](super::degraded::STORM) more times through its own reach.
    fn restart_storm(&mut self, at: usize, member: usize) {
        let first = match self.config.profile {
            super::Profile::Hostile(super::Plant::RequestStorm, _) => false,
            super::Profile::Hostile(super::Plant::HealBurst, _) => true,
            _ => return,
        };
        let since = self.round - self.host_start;
        let actor = owner_actor(member);
        let inside = self.faults.windows.iter().any(|window| {
            let phase = match (&window.close, first) {
                (super::faults::Close::Open, false) => true,
                (super::faults::Close::Healed { round, .. }, true) => {
                    since < round.saturating_add(window.recovery())
                }
                _ => false,
            };
            phase && window.reach.holds(actor)
        });
        if !inside {
            return;
        }
        let key = Key::Shard(self.cells[at].placement.shard);
        let mut client = self.owner_client(member, at);
        for _ in 0..super::degraded::STORM {
            let _ = client.read::<crate::failover::records::ShardRecord>(key);
        }
        self.planted = true;
    }
}
