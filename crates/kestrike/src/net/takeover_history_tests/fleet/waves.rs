//! The deploy wave of [`Scenario::Wave`](super::hosts::Scenario::Wave): each zone loop opens its deploy phase, a
//! controller starts one release by color, and each admitted planned restart reaches its owner process as a sealed
//! request.
//!
//! In a scenario whose duties take planned requests ([`Scenario::plans`](super::hosts::Scenario::plans)), every
//! tenure's serving duties run the production planned-request driver: [`Fleet::planned_duties`] builds them with a
//! capture policy ([`Duties::capturing`](crate::host::Duties::capturing)), a link of their own whose inbox the
//! request sink fills ([`Duties::linked`](crate::host::Duties::linked)), the request intake under the host's
//! request key ([`Duties::requesting`](crate::host::Duties::requesting)) and the roll cap
//! ([`Duties::rolling`](crate::host::Duties::rolling)), and [`Fleet::advance_clocks`] moves each
//! tenure's storage clock with the round, so a suffix step certifies its blocks. Every other scenario builds its
//! duties with the capture policy and the roll cap alone (`Fleet::duties_of`), over the storage's fixed clock.
//!
//! - ONE-ROUTE: [`Sink::deliver`] hands a request to the inbox of the tenure that serves the request's shard on the
//!   addressed host, the route a host's link side takes, and reports every other request as an unknown delivery,
//!   which the deploy phase resends. A cell's tenure takes requests while it holds the cell's slot of the live
//!   tenures with its duties built ([`Fleet::unlink_ended`]): between a tenure's drop and the next tenure's duties
//!   the cell has no route.
//! - CONTROLLER: the controller of a zone opens the deploy phase once, with an empty action log, starts the release's
//!   first color once every owner has acknowledged its workload and every zone has left its warm-up, and starts each
//!   later color once the gate marks the preceding color done.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::rc::Rc;

use crate::failover::planned::RequestKey;
use crate::failover::records::{Host, ShardRecord};
use crate::failover::rollout::{
    Action, Authorization, Bounds, Command, Decision, Detail, Family, FormatSet, Order, Reason,
    Release, State, Versions, Wave,
};
use crate::failover::zone_loop::deploy::Predecessor;
use crate::failover::zone_loop::directory::{Color, DirectoryState};
use crate::failover::zone_loop::sources::Delivery;
use crate::failover::zone_loop::sources::RequestSink;
use crate::host::link::{Inbound, Link, Request};
use crate::net::ownership::Shard;
use crate::storage::EngineBudget;

use super::super::{ROUND_US, Serving};
use super::hosts::Scenario;
use super::reconcile::loop_now;
use super::{Fleet, FleetDuties, Live};

/// The build digest every agent reports in a wave scenario, and the release's target: the wave restarts each owner
/// in place to the build it runs.
pub(crate) const DIGEST: [u8; 32] = [0x5A; 32];
pub(crate) const RELEASE: u64 = 1;
/// The colors the release restarts, in order: the first two placement partitions of each zone, which the fleet's
/// directory takes as colors.
pub(crate) const COLORS: [Color; 2] = [Color(0), Color(1)];
/// The planned exit's deadline each request carries, and the cap the duties set on it.
pub(crate) const DEADLINE_US: u32 = 400 * ROUND_US as u32;
/// The cell whose owner the wide wave restarts outside the gate before its first color starts: s3, owned by H3, the
/// named standby of H0's s0 and s1 and a host of the second color.
pub(crate) const PARTNER: usize = super::hosts::FAULTED;
/// The cell whose owner [`WaveCase::Apart`](super::hosts::WaveCase::Apart) restarts outside the gate once the first
/// color is done: s2, owned by H0 with H5 its standby. H0 is the named standby of H3's s3, and H3 stands by no shard
/// whose entry that exit runs on.
pub(crate) const APART: usize = 2;
/// The cell whose first restart request [`WaveCase::Retried`](super::hosts::WaveCase::Retried) lets pass its
/// deadline: s0, owned by H0, the first restart zone 1's gate admits and so its release's canary there.
pub(crate) const RETRIED: usize = 0;
/// The start time, in seconds, at which each zone's controller opens its deploy phase: the phase's request `n`
/// carries `Sequence::of(STARTED_S, n)`.
const STARTED_S: u32 = 1;
/// The `Reason` labels of a hold for a shard with no ready standby.
pub(crate) const UNPROTECTED_HOLDS: [&str; 2] = ["NoStandby", "Enrolling"];
/// For [`Scenario::HandoffWave`], `behind_due` uses this many rounds as the minimum age of a released transfer in
/// the reconciler's zone.
pub(crate) const BEHIND_ROUNDS: u64 = 300;
/// A host of [`Scenario::HandoffWave`] sets its agent's staleness bound to this many rounds.
pub(crate) const STALE_ROUNDS: u64 = 3;

fn progress() -> u64 {
    static ROUNDS: std::sync::LazyLock<u64> = std::sync::LazyLock::new(|| {
        let set = std::env::var("WALK_PROGRESS").ok();
        set.map_or(600, |rounds| rounds.parse().expect("a count of rounds"))
    });
    *ROUNDS
}

/// The gate's bounds at simulation scale: `hosts` hosts and one handoff in flight per zone, an observation window
/// of four report periods, a progress bound of 600 rounds, a hold alarm after 400 rounds, a retry backoff of 40 rounds
/// and a spacing of zero.
pub(crate) fn bounds(hosts: u8) -> Bounds {
    let rounds = |count: u64| count * ROUND_US;
    let bounds = Bounds::new(
        u32::from(hosts),
        1,
        rounds(4 * super::hosts::REPORT_ROUNDS),
        rounds(progress()),
        rounds(400),
        rounds(40),
        0,
        u64::MAX,
    );
    bounds.expect("the wave's gate bounds")
}

/// The release every zone's controller starts: [`DIGEST`] as target, its format set the current build's.
pub(crate) fn release() -> Release {
    Release {
        id: RELEASE,
        target: DIGEST,
        configuration: [0; 32],
        policy: 0,
        colors: COLORS.to_vec(),
        formats: vec![(DIGEST, FormatSet::current())],
    }
}

pub(crate) fn release_sealing(schema: u16) -> Release {
    let current = FormatSet::current();
    let (low, high) = current.versions(Family::Report).reads;
    let schema = u32::from(schema);
    let mut rows = Family::ALL.map(|family| current.versions(family));
    rows[Family::Report.position()] = Versions {
        reads: (low.min(schema), high.max(schema)),
        writes: (schema, schema),
    };
    let set = FormatSet::new(rows).expect("a set that reads what it writes");
    Release {
        formats: vec![(DIGEST, set)],
        ..release()
    }
}

/// The shard whose transfer the duty stores watch and its target, in the planned handoff's ended form: the first
/// write of that shard's record that names the target owner ends the target's live attach first
/// ([`end_before_transfer`]).
pub(crate) type EndAt = Rc<std::cell::Cell<Option<(Shard, Host)>>>;

/// Ends `target`'s live attach of the active volume in `store` when `write` is the first write of `shard`'s record
/// that names `target` owner, the transfer the outgoing duties' lane job commits after its enrollment read; the
/// write itself then commits over a record whose target's attach ended in the same instant.
pub(crate) fn end_before_transfer(
    ends: &EndAt,
    store: &crate::storage::store::sim::Shared,
    key: &crate::storage::store::Key,
    write: &crate::storage::store::Write,
) {
    use crate::failover::records::{EventKind, Record, ShardRecord, VolumeRecord};
    use crate::storage::store::{Key, Write};
    let Some((shard, target)) = ends.get() else {
        return;
    };
    let (Write::Create(value) | Write::Exact { value, .. }) = write;
    let named = *key == Key::Shard(shard)
        && ShardRecord::decode(value).is_ok_and(|record| record.owner == target);
    if !named {
        return;
    }
    ends.set(None);
    let active = ShardRecord::decode(value)
        .expect("a decoded transfer")
        .active;
    let mut client = crate::storage::store_tests::client(store);
    let read = (client.read::<VolumeRecord>(Key::Volume(active)))
        .expect("the fleet's store answers the volume read");
    let Some(seq) = read.value().live(target) else {
        return;
    };
    let mut next = read.value().clone();
    if let Some(entry) = next.events.iter_mut().find(|entry| entry.seq == seq) {
        entry.kind = EventKind::Ended;
    }
    (client.replace(&read, next)).expect("the attach end commits");
}

/// The planned handoff's operation.
pub(crate) fn handoff_id() -> crate::failover::report::ExitOperation {
    crate::failover::report::ExitOperation::new([0x16; 16]).expect("a nonzero operation")
}

fn open(
    zone_loop: &mut super::reconcile::Loop,
    (hosts, deadline_us): (u8, u32),
    record: &Record,
    now: u64,
    named: Predecessor,
) {
    let gate = crate::failover::reconcile::StandbyGate::qualified();
    let deadline = NonZeroU32::new(deadline_us).expect("a nonzero deadline");
    let started_s = STARTED_S + record.opens;
    let opened = zone_loop.open_deploy(&gate, bounds(hosts), deadline, started_s, named);
    opened.expect("the deploy phase opens");
    let handed = record.handed.clone();
    let rebuilt = zone_loop.rebuild_deploy(record.log.clone(), Vec::new(), handed, now);
    assert_eq!(rebuilt, Some(Ok(())), "the controller's record rebuilds");
}

#[derive(Debug, Default)]
struct Record {
    log: Vec<crate::failover::rollout::Action>,
    handed: Option<crate::failover::rollout::Handover>,
    opens: u32,
}

/// A request the sink routed: `tenure` is the tenure the routed request binds, and `taken` holds when the serving
/// tenure's inbox accepted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Handed {
    pub(crate) round: u64,
    pub(crate) host: u64,
    pub(crate) shard: u32,
    pub(crate) tenure: crate::oracle::Tenure,
    pub(crate) taken: bool,
}

/// The planned handoff's transfer through the deploy phase, in [`Scenario::PlannedHandoff`]: the round the gate
/// admitted it, the shard, the outgoing owner's host and the target, the directory state the admitting tick's survey
/// read for the target, the round the sink handed it to the outgoing owner's tenure, and the round the fleet ended
/// that tenure after its duties stopped on the transfer, with the tenure.
///
/// [`Scenario::PlannedHandoff`]: super::hosts::Scenario::PlannedHandoff
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Transfer {
    pub(crate) round: u64,
    pub(crate) shard: u32,
    pub(crate) from: u64,
    pub(crate) to: u64,
    /// The state of the target's entry in the zone view of the survey the admitting tick actuated. `None` where that
    /// survey holds no zone view or its view lists no entry of the target.
    pub(crate) target_state: Option<DirectoryState>,
    pub(crate) handed: Option<u64>,
    pub(crate) stopped: Option<(u64, crate::oracle::Tenure)>,
    /// The first recovery the loop read of the target as the shard's owner: the round of the first tick at which
    /// the report the loop read of the target held the shard's owner entry at the stored record's tenure with a
    /// recovery kind, then that tenure and the entry's recovery kind and outcome.
    pub(crate) recovered: Option<(
        u64,
        crate::oracle::Tenure,
        crate::failover::report::RecoveryKind,
        Option<crate::failover::report::RecoveryOutcome>,
    )>,
}

/// One zone controller's progress through the release's colors: whether it opened the deploy phase, and the index
/// in [`COLORS`] of the color it started last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Controller {
    opened: bool,
    renew: bool,
    sent: u32,
    started: Option<usize>,
    /// The index in [`COLORS`] of the last color whose restarts [`Fleet::log_wave`] read at a `Done` outcome.
    checked: Option<usize>,
    /// Each cell of the zone and its record's attempt count when the controller started its last color.
    attempts: Vec<(usize, u32)>,
    /// The planned restart the controller sent for [`PARTNER`] outside the gate, on the wide wave.
    injected: bool,
    /// Whether the gate admitted the controller's `Handoff` command, in the planned handoff.
    handed: bool,
    /// Whether a fault cell's controller abandoned the resumed handoff.
    abandoned: bool,
    refused: bool,
}

/// What the waves of a run did, which the wave scenario's checks read: the requests the sink routed; each admission
/// as `(round, zone, host, shard)`; each color a zone's controller started as `(round, zone, color)`; and each change
/// of a zone's gate state, with its reason's label. Every round counts from the hosts' start, as the reconcilers'
/// log counts its rounds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct WaveLog {
    pub(crate) handed: Vec<Handed>,
    pub(crate) replayed: Vec<usize>,
    pub(crate) admitted: Vec<(u64, u16, u64, u32)>,
    pub(crate) colors: Vec<(u64, u16, u16)>,
    pub(crate) states: Vec<(u64, u16, State, Option<String>)>,
    /// Each admission whose owner host and standby host of one shard were in flight together: the round, the shard
    /// and the hosts in flight, read from the shard records at the admission and the hosts' reports the loop read.
    pub(crate) together: Vec<(u64, u32, Vec<u64>)>,
    /// Each admission of a host whose earlier admitted restart had not yet restarted its shard, or had restarted it
    /// on that host with the new tenure's bring-up still in progress: the round, the host and the two shards. A retry
    /// takes its parent's place and is read against its host's other admissions.
    pub(crate) loads: Vec<(u64, u64, u32, u32)>,
    /// Each color a zone's gate read done while a shard its hosts owned kept the attempt count it had when the color
    /// started: the round, the zone, the color and the shard.
    pub(crate) unrestarted: Vec<(u64, u16, u16, u32)>,
    /// Each admitted restart that restarted its shard on its host: the zone, the host, the shard and the round.
    pub(crate) restarted: Vec<(u16, u64, u32, u64)>,
    /// The rounds at which a zone's gate read a partner of an admission candidate in flight.
    pub(crate) partnered: Vec<u64>,
    /// Each host a report the loops read showed with an exit in progress or an active roll.
    pub(crate) exiting: Vec<u64>,
    /// Each admission of a host that owned a shard with no live standby holding an enrolled pair: the round, the
    /// host and that shard, read from the store's shard and volume records at the admission.
    pub(crate) unprotected: Vec<(u64, u64, u32)>,
    /// Each deploy phase that read an admitted restart's shard held or refused on its host and left its gate short of
    /// a `RestartRefused` halt: the round, the zone and the shard.
    pub(crate) unhalted: Vec<(u64, u16, u32)>,
    /// Each transfer the deploy phase admitted, in the planned handoff.
    pub(crate) transfers: Vec<Transfer>,
    /// Each change of the exit status the reports the loop read show for a transfer's shard on its outgoing host:
    /// the round, the shard and the status.
    pub(crate) exits: Vec<(u64, u32, crate::failover::report::ExitStatus)>,
    /// The steps a handoff fault cell's fault met, and whether the outgoing owner's process crashed.
    pub(crate) met: Vec<super::handoff_faults::Step>,
    pub(crate) armed: bool,
    pub(crate) crashed: bool,
    /// Each admitted restart that came before the checkpoint of a new tenure it waits for: the round, the zone, the
    /// admitted shard and the earlier admitted shard whose record, read from the store at the admission, kept the
    /// attempt count of its own admission or named no checkpoint of its tenure. The earlier shards read are the
    /// canary of the admitted restart's release in its zone, which is the first admitted restart of that release
    /// that no retry replaced, and every admitted restart of that release on a host of an earlier color. The wait
    /// for an earlier restart ends once a tick of its zone's loop after its admission ends with the shard's record
    /// showing the attempt count above the admission's and a checkpoint of the session of the tenure the record
    /// names, or showing another owner than the admitted host. An ended wait stays ended through each later restart
    /// of that shard, such as the one [`WaveCase::Apart`](super::hosts::WaveCase::Apart) runs outside the gate,
    /// while the tenure that restart opened has yet to name a checkpoint.
    pub(crate) early: Vec<(u64, u16, u32, u32)>,
    /// The duty store's answer to each write that met a step of the cell's fault, and the rounds in which the armed
    /// cell's duty store was down.
    pub(crate) answered: Vec<super::handoff_faults::Answered>,
    pub(crate) down_rounds: u64,
    /// The binding each tenure's ledger gave a request its intake decoded, in order over the run.
    pub(crate) bound: Vec<crate::failover::planned::Binding>,
    /// Each change of the owner and attempt count a zone's loop read in the shard record of a transfer's shard: the
    /// round, the shard, the owner and the attempt count of the record the tick's survey read. A tick whose survey
    /// read no record of the shard adds no row, so two adjacent rows of a shard are two successive reads of its
    /// zone's loop.
    pub(crate) owners: Vec<(u64, u32, u64, u32)>,
    /// Each transfer a deploy phase released, in the order its gate released them.
    pub(crate) released: Vec<Released>,
    pub(crate) refusals: Vec<(u64, u16, Reason, Option<Detail>)>,
    pub(crate) resealed: u32,
    /// The log records each distinct `(zone, host, schema)` observed in a report once `restarted` contains the
    /// `(zone, host)` pair.
    pub(crate) schemas: Vec<(u16, u64, u16)>,
    pub(crate) admissions: Vec<crate::failover::rollout::Action>,
    pub(crate) unreleased: Vec<(u16, crate::failover::rollout::Action)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RefusedCommand {
    pub(crate) round: u64,
    pub(crate) zone: u16,
    pub(crate) reason: Reason,
    pub(crate) outcome: (State, Option<Reason>),
}

/// A transfer a deploy phase released: the gate of `zone` listed an unreleased transfer of `shard` to host `to` from
/// the tick of round `admitted` on, listed none after the tick of round `round`, and the zone's controller had sent
/// no `Abandon` by then. A gate lists an action it admitted until it grades the action verified, a retry on the same
/// shard replaces it or an `Abandon` ends it, so such a transfer left flight on the gate's own grade. The rows hold
/// while a zone's loop keeps its gate: no scenario whose duties take planned requests replaces a loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Released {
    pub(crate) round: u64,
    pub(crate) zone: u16,
    pub(crate) shard: u32,
    pub(crate) to: u64,
    pub(crate) admitted: u64,
}

/// One admitted restart that no retry replaced: its zone and release, the admitted host with its place in the
/// release's color order, the cell, the record's attempt count at the admission, and whether a record its zone's loop
/// logged since then named the checkpoint of the tenure that restart opened, or another owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Restart {
    zone: u16,
    release: u64,
    host: u64,
    color: Option<usize>,
    cell: usize,
    attempts: u32,
    published: bool,
}

/// What an admission met in its zone's rows ([`Waves::admit`]): the cell of an earlier admission of its host that
/// had yet to restart its shard or to end its new tenure's bring-up, and the cell of each admitted restart it waits
/// for whose new tenure had named no checkpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Met {
    pub(super) load: Option<usize>,
    pub(super) early: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Takes {
    Record,
    Log,
    Unopened,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    Resume,
    Start,
    StartAt(usize),
    Rollback,
    Abandon,
}

#[derive(Debug)]
pub(super) struct Walk {
    pub(super) takes: Takes,
    pub(super) predecessor: Predecessor,
    pub(super) down: u64,
    pub(super) until: u64,
    pub(super) later: Option<Takes>,
    pub(super) fits: bool,
    pub(super) acts: Vec<(u64, Act)>,
    pub(super) shown: Vec<String>,
    pub(super) last: String,
    pub(super) served: std::collections::BTreeMap<usize, bool>,
    pub(super) gaps: Vec<(u32, u64, Option<u64>)>,
    pub(super) doubles: Vec<(u64, u32, Vec<u64>)>,
    pub(super) moves: Vec<(u64, u32, u64)>,
    pub(super) counts: Vec<(u32, u32, u64)>,
    pub(super) beside: Vec<(u64, u64, Vec<u64>, Vec<u32>)>,
    pub(super) seen: usize,
    pub(super) start: u64,
    pub(super) behind: Vec<u64>,
    pub(super) rel: Vec<(u64, Act)>,
    pub(super) gone: Option<(usize, u64)>,
    pub(super) losses: usize,
    pub(super) died: Option<u64>,
    pub(super) first: Vec<(u64, String)>,
    pub(super) opened: bool,
    pub(super) classes: Vec<(u32, String)>,
}

impl Walk {
    pub(super) fn new(takes: Takes, predecessor: Predecessor, down: u64) -> Self {
        Self {
            takes,
            predecessor,
            down,
            until: 1_500,
            later: None,
            fits: false,
            acts: Vec::new(),
            shown: Vec::new(),
            last: String::new(),
            served: std::collections::BTreeMap::new(),
            gaps: Vec::new(),
            doubles: Vec::new(),
            moves: Vec::new(),
            counts: Vec::new(),
            beside: Vec::new(),
            seen: 0,
            start: 0,
            behind: Vec::new(),
            rel: Vec::new(),
            gone: None,
            losses: 0,
            died: None,
            first: Vec::new(),
            opened: false,
            classes: Vec::new(),
        }
    }
}

/// The tenures' links by cell index, which the sink routes a request to, the zone controllers, the admitted
/// restarts whose shard has yet to restart (`(zone, host, cell, attempts at admission)`), those whose warm load is
/// in progress, and the log. A cell's link is the one its tenure's duties were built with
/// ([`Fleet::planned_duties`]), and it leaves the map at the first turn that finds that tenure out of the cell's
/// slot ([`Fleet::unlink_ended`]).
#[derive(Debug, Default)]
pub(crate) struct Waves {
    links: Rc<RefCell<BTreeMap<usize, &'static Link>>>,
    controllers: BTreeMap<u16, Controller>,
    records: BTreeMap<u16, Record>,
    pub(super) lost: Vec<u64>,
    pub(super) walk: Option<Walk>,
    pending: Vec<(u16, u64, usize, u32)>,
    /// Each admitted restart that restarted its shard on its host, while a bring-up of that cell is listed
    /// (`Fleet::rising_at`): the zone, the host and the cell. The restart's warm load runs inside that bring-up,
    /// which stays listed until the host loop has looked at the new tenure's active client session.
    loading: Vec<(u16, u64, usize)>,
    /// The admitted restarts of the run, in admission order.
    restarts: Vec<Restart>,
    /// The hosts of each zone that the report its loop read last showed with an exit in progress or an active roll.
    exiting_now: BTreeMap<u16, Vec<u64>>,
    /// The cell whose handed transfer opens the neighbours' window on the host loop's next pass.
    window: Option<usize>,
    /// Each zone whose loop ran a tick that began with its gate halted: the status that tick sealed shows the halt.
    halted: std::collections::BTreeSet<u16>,
    /// The transfer whose target's attach the duty stores end, in the planned handoff's ended form.
    pub(super) ends: EndAt,
    /// The transfers each zone's gate listed unreleased after its loop's last tick, by shard: the transfer's target
    /// and the round of the tick that first listed it.
    flying: BTreeMap<u16, BTreeMap<u32, (u64, u64)>>,
    /// The handoff fault cell's hook, which the duty stores share.
    pub(super) fault: super::handoff_faults::FaultHook,
    log: Rc<RefCell<WaveLog>>,
    pub(super) refused: Rc<RefCell<Vec<RefusedCommand>>>,
}

impl Waves {
    /// Whether a report a zone's loop read showed `status` as the exit status of a transfer's shard on its outgoing
    /// host.
    pub(super) fn exit_read(&self, status: crate::failover::report::ExitStatus) -> bool {
        (self.log.borrow().exits.iter()).any(|(.., read)| *read == status)
    }

    pub(super) fn first_transfer(&self) -> Option<(u32, u64, u64)> {
        let log = self.log.borrow();
        let transfer = log.transfers.first()?;
        Some((transfer.shard, transfer.from, transfer.to))
    }

    /// The waves of a run that starts. The intake's bindings are a record of the thread, so the ones an earlier run
    /// of the thread left are dropped here.
    pub(crate) fn start() -> Self {
        let _ = crate::host::duties::transfer_tests::bindings();
        Self::default()
    }

    /// The run's log, with the bindings the tenures' ledgers gave since [`Waves::start`]; the read takes them.
    pub(crate) fn log(&self) -> WaveLog {
        let mut log = self.log.borrow().clone();
        let hook = self.fault.borrow();
        log.met = hook.met.clone();
        log.armed = hook.armed.is_some();
        log.crashed = hook.dropped;
        log.answered = hook.answered.clone();
        log.down_rounds = hook.down_rounds;
        log.bound = crate::host::duties::transfer_tests::bindings();
        log
    }

    /// Reads `zone`'s cells and their shard records into the rows. An admitted restart's wait ends, for the rest of
    /// the run, once the record reads an attempt count above the admission's on the admitted host and names a
    /// checkpoint of its own tenure's session; a record that names another owner ends the wait, as a takeover of
    /// the admitted shard does. An admission whose record reads a higher attempt count than at the admission
    /// leaves the pending rows, and the call returns each such admission's host and cell, the last admitted first.
    pub(super) fn latch(
        &mut self,
        zone: u16,
        records: &[(usize, ShardRecord)],
    ) -> Vec<(u64, usize)> {
        for row in &mut self.restarts {
            let record = (records.iter())
                .find(|(cell, _)| *cell == row.cell)
                .map(|(_, r)| r);
            let Some(record) = record.filter(|_| row.zone == zone && !row.published) else {
                continue;
            };
            let session = u32::try_from(record.generation.get()).ok().and_then(|g| {
                let epoch = record.attempts.checked_mul(2)?;
                Some(crate::net::ownership::session_of(g, epoch))
            });
            let named =
                (record.checkpoint.zip(session)).is_some_and(|(named, own)| named.session == own);
            row.published =
                record.owner.get() != row.host || (record.attempts > row.attempts && named);
        }
        let mut left = Vec::new();
        for index in (0..self.pending.len()).rev() {
            let (of, host, at, attempts) = self.pending[index];
            let moved =
                (records.iter()).any(|(cell, record)| *cell == at && record.attempts > attempts);
            if of == zone && moved {
                self.pending.remove(index);
                left.push((host, at));
            }
        }
        left
    }

    /// Takes `zone`'s admission of `action` on `cell` into the rows and returns what it met there; `color` is the
    /// admitted host's place in the release's color order.
    ///
    /// A retry first takes its parent's place, the last admission of its cell: the gate admits a retry on its
    /// parent's host and tenure once the parent's exit resumed in place, so the parent restarts nothing and its
    /// tenure names no new checkpoint. The admission then meets a load of its host in the first row of its zone that
    /// holds that host: an admission yet to restart its shard, or one whose new tenure's bring-up is still listed.
    /// A restart then waits for the canary of its release in the zone, the first
    /// admitted restart of that release left in the rows, and for every admitted restart of its release on a host
    /// of an earlier color.
    pub(super) fn admit(
        &mut self,
        zone: u16,
        action: &Action,
        cell: usize,
        color: Option<usize>,
    ) -> Met {
        let host = action.host.get();
        let retried = action.retry > 0;
        let parent = (self.pending.iter()).rposition(|&(_, _, at, _)| at == cell);
        if let Some(parent) = parent.filter(|_| retried) {
            self.pending.remove(parent);
        }
        let waiting = (self.pending.iter()).map(|&(of, held, at, _)| (of, held, at));
        let load = waiting
            .chain(self.loading.iter().copied())
            .find(|(of, held, _)| *of == zone && *held == host)
            .map(|(_, _, at)| at);
        self.pending.push((zone, host, cell, action.shard.2));
        let Some(release) = action.release() else {
            return Met {
                load,
                early: Vec::new(),
            };
        };
        let parent = self.restarts.iter().rposition(|row| row.cell == cell);
        if let Some(parent) = parent.filter(|_| retried) {
            self.restarts.remove(parent);
        }
        let early = (self.restarts.iter())
            .filter(|row| row.zone == zone && row.release == release)
            .enumerate()
            .filter(|(at, row)| *at == 0 || row.color < color)
            .filter(|(_, row)| !row.published)
            .map(|(_, row)| row.cell)
            .collect();
        self.restarts.push(Restart {
            zone,
            release,
            host,
            color,
            cell,
            attempts: action.shard.2,
            published: false,
        });
        Met { load, early }
    }
}

/// The request sink of one actuation, over each cell's shard and the host that served it at the actuation.
pub(crate) struct Sink {
    links: Rc<RefCell<BTreeMap<usize, &'static Link>>>,
    cells: Vec<(Shard, Host)>,
    round: u64,
    log: Rc<RefCell<WaveLog>>,
    /// Under [`Plant::RequestDropped`](super::Plant::RequestDropped) the sink answers `Delivered` and hands nothing.
    dropped: bool,
    /// Whether the sink withheld a request under `dropped`: one that decoded under the addressed host's key, which
    /// the unplanted sink logs and hands to a tenure that takes it.
    pub(super) withheld: bool,
    /// In the refused fault cell the sink reseals each request one attempt below the tenure it names.
    stale: bool,
    /// In the retried wave case, the shard whose request the sink reseals with a deadline of one microsecond when it
    /// is the first request of its zone's deploy phase, so the owner's planned exit resumes in place on its deadline:
    /// [`RETRIED`]'s, whose restart zone 1's phase sends first.
    short: Option<Shard>,
}

impl RequestSink for Sink {
    fn deliver(
        &mut self,
        host: Host,
        request: &[u8; crate::failover::planned::REQUEST_LEN],
    ) -> Delivery {
        let key = RequestKey::derive(&super::hosts::host_key(host));
        let Ok(authenticated) = crate::failover::planned::decode(request, host, &key) else {
            return Delivery::Unknown;
        };
        let shard = authenticated.request().shard;
        let at = (self.cells.iter()).position(|&(of, holder)| of == shard && holder == host);
        let link = at.and_then(|at| self.links.borrow().get(&at).copied());
        if self.dropped {
            self.withheld = true;
            return Delivery::Delivered;
        }
        let resealed;
        let mut bound = *authenticated.request();
        let first = bound.sequence == crate::failover::planned::Sequence::of(STARTED_S, 1);
        let request = match (self.stale, self.short == Some(shard) && first) {
            (true, _) => {
                bound.attempts = bound.attempts.saturating_sub(1);
                resealed = crate::failover::planned::encode(&bound, &key);
                &resealed
            }
            (false, true) => {
                bound.deadline_us = NonZeroU32::MIN;
                resealed = crate::failover::planned::encode(&bound, &key);
                &resealed
            }
            (false, false) => request,
        };
        let tenure = crate::oracle::Tenure {
            g: bound.generation.get(),
            a: u64::from(bound.attempts) * 2,
        };
        let taken = (link.zip(Request::new(request)))
            .is_some_and(|(link, request)| link.inbox.deliver(Inbound::Request(request)));
        self.log.borrow_mut().handed.push(Handed {
            round: self.round,
            host: host.get(),
            shard: shard.get(),
            tenure,
            taken,
        });
        match taken {
            true => Delivery::Delivered,
            false => Delivery::Unknown,
        }
    }
}

impl<'c> Fleet<'c> {
    /// Whether a tenure of cell `at` ended its duties at the planned exit.
    pub(super) fn planned_exit(&self, at: usize) -> bool {
        self.cells[at].planned_exit()
    }

    /// `duties` with the planned-request driver in a scenario whose duties take planned requests: a capture policy, a
    /// link of their own, which [`Sink`] routes cell `at`'s
    /// requests to, the request intake under the holder host's request key and the roll cap, each exit capped at
    /// [`DEADLINE_US`]. The link carries the recovery status of the holder's owner process as `host::recover` or
    /// `host::stand_by` marked it for the sequence that acquired the tenure (`Cell::marked`), so the tenure's
    /// report entry states that sequence's kind and outcome. Every other scenario gets `duties` back as they are.
    ///
    /// # Panics
    ///
    /// When the duties refuse the capture policy: a wave run needs every tenure to drain through it.
    pub(super) fn planned_duties<'w>(
        &self,
        at: usize,
        serving: &Serving<'w>,
        duties: FleetDuties<'w>,
    ) -> FleetDuties<'w> {
        if !self.config.scenario.plans() {
            return duties;
        }
        let member = self.cells[at].holder;
        let host = self.topology.members[member].host;
        let now_us = serving.turn * ROUND_US;
        // A tenure that opens once its zone's wave has started takes the policy whose time ceiling is due at its
        // open, so the record names a checkpoint of its own tenure. One that opened before the wave over a named
        // checkpoint publishes only for its planned exit. A cold tenure owes its first publication from its open
        // under either policy (`Duties::settle`).
        let zone = self.cells[at].placement.zone.0;
        let waving = (self.waves.controllers.get(&zone)).is_some_and(|c| c.started.is_some());
        let policy = match waving {
            true => super::open_policy(now_us),
            false => super::standing_policy(now_us),
        };
        let Ok(duties) = duties.capturing(policy, EngineBudget::unlimited()) else {
            panic!("cell {at}'s duties refused the wave's capture policy");
        };
        let link: &'static Link = Box::leak(Box::default());
        self.waves.links.borrow_mut().insert(at, link);
        let key = RequestKey::derive(&super::hosts::host_key(host));
        let cap = super::roll_cap();
        let run = self.run_or_start(member, at);
        duties
            .linked(crate::host::duties::Linked {
                link,
                run,
                status_us: 0,
                recovery: Some(self.cells[at].marked(host)),
                ended: self.behind(member, at, run.1),
            })
            .requesting(key, cap)
            .rolling(cap, 0)
    }

    /// Sets each live tenure's storage clock to the round's time, in a scenario whose duties take planned requests.
    pub(super) fn advance_clocks(&self, live: &Live<'_>) {
        if !self.config.scenario.plans() {
            return;
        }
        let now_ns = (self.round * ROUND_US)
            .saturating_mul(1_000)
            .saturating_add(self.clock_ahead_ns);
        for serving in live.iter().flatten() {
            crate::storage::owner_fixture::set_clock(serving.storage, &[Some(now_ns)]);
        }
    }

    /// Drops the link of each cell whose slot of `live` holds no tenure with serving duties: a tenure that a crash,
    /// a teardown or a takeover took out of its slot, and the tenure before one that is still in its bring-up. The
    /// sink then finds no link for the cell and answers an unknown delivery until the cell's next tenure builds its
    /// duties. A tenure that holds its slot keeps its link, one whose duties named an exit and one of a paused host
    /// included. [`Fleet::turn`] calls this ahead of the reconcilers' round, the one step that builds a sink.
    pub(super) fn unlink_ended(&self, live: &Live<'_>) {
        let serves =
            |at: usize| (live[at].as_ref()).is_some_and(|serving| serving.duties.is_some());
        self.waves.links.borrow_mut().retain(|&at, _| serves(at));
    }

    /// The request sink of an actuation, in a scenario whose duties take planned requests.
    pub(super) fn sink(&self) -> Option<Sink> {
        if !self.config.scenario.plans() {
            return None;
        }
        let cells = (self.cells.iter())
            .map(|cell| {
                let holder = self.topology.members[cell.holder].host;
                (cell.placement.shard, holder)
            })
            .collect();
        let dropped = [
            super::Plant::RequestDropped,
            super::Plant::UnrestartedHealthy,
        ]
        .into_iter()
        .any(|plant| self.config.planted(plant));
        let retried = self.config.scenario.wave().and_then(|(_, case)| case)
            == Some(super::hosts::WaveCase::Retried);
        Some(Sink {
            links: self.waves.links.clone(),
            cells,
            round: self.round - self.host_start,
            log: self.waves.log.clone(),
            dropped,
            withheld: false,
            stale: self.config.scenario.handoff_fault()
                == Some(super::handoff_faults::HandoffFault::Refused)
                && !self.config.planted(super::Plant::FaultUnarmed),
            short: retried.then_some(self.cells[RETRIED].placement.shard),
        })
    }

    pub(super) fn control_open(&mut self, r: usize) {
        let scenario = self.config.scenario;
        let (hosts, deadline_us) = match (scenario.hands_off(), scenario.wave()) {
            (Some(_), _) => {
                let unarmed = self.config.planted(super::Plant::FaultUnarmed);
                match scenario.handoff_fault() {
                    Some(super::handoff_faults::HandoffFault::Deadline) if !unarmed => (1, 1),
                    _ => (1, DEADLINE_US),
                }
            }
            (None, Some((hosts, _))) => (hosts, DEADLINE_US),
            (None, None) => return,
        };
        let zone = self.reconcilers[r].zone;
        let now = loop_now(self.round);
        let controller = self.waves.controllers.entry(zone.0).or_default();
        let record = self.waves.records.entry(zone.0).or_default();
        record.opens += u32::from(controller.opened);
        controller.renew = controller.opened;
        if controller.opened {
            (self.waves.log.borrow_mut().replayed).push(record.log.len());
        }
        let zone_loop = self.reconcilers[r]
            .zone_loop
            .as_mut()
            .expect("an open loop");
        if r == 0
            && controller.opened
            && let Some(walk) = self.waves.walk.as_mut()
        {
            let round = self.round.saturating_sub(self.host_start);
            if !walk.rel.is_empty() {
                walk.acts = (walk.rel.iter())
                    .map(|&(at, act)| (round + at, act))
                    .collect();
            }
            walk.opened = true;
            walk.shown.push(format!("{round:>5}  a loop starts"));
        }
        let mut named = Predecessor::Read;
        if r == 0
            && controller.opened
            && let Some(walk) = self.waves.walk.as_ref()
        {
            named = walk.predecessor;
            let first = record.opens == 1;
            match walk.later.filter(|_| !first).unwrap_or(walk.takes) {
                Takes::Record => {}
                Takes::Log => record.handed = None,
                Takes::Unopened => return,
            }
        }
        open(zone_loop, (hosts, deadline_us), record, now, named);
        controller.opened = true;
    }

    pub(super) fn lose_loop(&mut self) {
        let round = self.round.saturating_sub(self.host_start);
        if self.host_start == 0 || self.reconcilers[0].status != super::reconcile::Status::Running {
            return;
        }
        let due = match self.waves.walk.as_mut() {
            None => self.waves.lost.contains(&round),
            Some(walk) => {
                let due = (self.waves.lost.get(walk.losses)).is_some_and(|&lost| lost <= round);
                walk.losses += usize::from(due);
                if due {
                    walk.shown.push(format!("{round:>5}  the loop is lost"));
                }
                due
            }
        };
        if due {
            self.drop_loop(0);
        }
    }

    pub(super) fn walk_withholds(&self, member: usize) -> bool {
        let round = self.round.saturating_sub(self.host_start);
        let gone = (self.waves.walk.as_ref()).and_then(|walk| walk.gone);
        self.host_start > 0 && gone.is_some_and(|(of, from)| of == member && round >= from)
    }

    pub(super) fn walked(&mut self, r: usize) -> bool {
        let round = self.round.saturating_sub(self.host_start);
        if r != 0 || self.host_start == 0 {
            return false;
        }
        let lost = self.waves.lost.iter().any(|&lost| lost <= round);
        let zone = self.reconcilers[r].zone;
        let opens = (self.waves.records.get(&zone.0)).map_or(0, |record| record.opens);
        let sealing = self.sealing;
        let Some(walk) = self.waves.walk.as_mut() else {
            return false;
        };
        let at = |&(due, _): &(u64, Act)| due <= round;
        let mut acts = Vec::new();
        while walk.acts.first().is_some_and(at) {
            acts.push(walk.acts.remove(0).1);
        }
        let controller = self.waves.controllers.entry(zone.0).or_default();
        if lost {
            controller.renew = false;
        }
        let started = controller.started.unwrap_or(0);
        for act in acts {
            let color = match act {
                Act::StartAt(color) => color,
                _ => started,
            };
            let zone_loop = self.reconcilers[r]
                .zone_loop
                .as_mut()
                .expect("an open loop");
            let until_us = u64::MAX - u64::from(u32::MAX) + u64::from(opens) + round;
            let release = sealing.map_or_else(release, release_sealing);
            let authorization = Authorization {
                wave: Wave {
                    zone,
                    color: COLORS[color],
                },
                target: DIGEST,
                until_us,
            };
            let mut order = || {
                controller.sent += 1;
                Order::of(STARTED_S + opens, controller.sent)
            };
            let commands = match act {
                Act::Resume => vec![Command::Resume { order: order() }],
                Act::Start | Act::StartAt(_) => vec![Command::Start {
                    release,
                    authorization,
                    order: order(),
                }],
                Act::Rollback => {
                    let release = Release {
                        id: RELEASE + 1,
                        ..release
                    };
                    vec![Command::Rollback {
                        release,
                        authorization,
                        order: order(),
                    }]
                }
                Act::Abandon => (zone_loop.unreleased().unwrap_or_default().iter())
                    .map(|action| Command::Abandon { id: action.id })
                    .collect(),
            };
            for command in commands {
                let sent = zone_loop.command(command);
                walk.shown
                    .push(format!("{round:>5}  the person sends {act:?}: {sent:?}"));
            }
        }
        lost
    }

    pub(super) fn walk_round(&mut self, live: &Live<'_>) {
        if self.host_start == 0 || self.waves.walk.is_none() {
            return;
        }
        let round = self.round - self.host_start;
        let fired = self
            .faults
            .fired
            .first()
            .copied()
            .flatten()
            .map(|(at, _)| at);
        let withheld = (self.waves.walk.as_ref().and_then(|walk| walk.gone))
            .filter(|&(member, from)| {
                round >= from && self.reruns.values().any(|&(of, ..)| of == member)
            })
            .map(|_| round);
        let mut losses = Vec::new();
        if let Some(walk) = self.waves.walk.as_mut()
            && walk.died.is_none()
            && let Some(died) = fired.or(withheld)
        {
            walk.died = Some(died);
            walk.shown
                .push(format!("{died:>5}  the host's fault fires"));
            losses = walk.behind.iter().map(|behind| died + behind).collect();
        }
        self.waves.lost.extend(losses);
        self.waves.lost.sort_unstable();
        let zone = self.reconcilers[0].zone;
        let slots = |at: usize| {
            let deposed = (self.deposed.iter().enumerate())
                .filter(move |(_, (of, _))| *of == at)
                .map(|(index, _)| self.cells.len() + index);
            std::iter::once(at).chain(deposed)
        };
        let mut read = Vec::new();
        for at in self.zone_cells(zone) {
            let record = self.record_now(at);
            let running = |slot: &usize| self.stepping(*slot);
            let tenures: Vec<&super::Serving<'_>> = slots(at)
                .filter(running)
                .filter_map(|slot| live.get(slot).and_then(Option::as_ref))
                .collect();
            let served = (tenures.iter()).any(|held| super::serves(&self.cells[at], held, &record));
            let owners: Vec<u64> = (tenures.iter())
                .filter(|held| {
                    held.duty_exit.is_none()
                        && held.owner.authority_report().state
                            == crate::failover::serving::State::Serving
                        && held.owner.readiness() == crate::storage::Readiness::Live
                })
                .map(|held| held.host.get())
                .collect();
            let shard = self.cells[at].placement.shard.get();
            read.push((at, shard, served, owners, record.owner.get()));
        }
        let down: Vec<u64> = (self.hosts.iter().zip(&self.topology.members))
            .filter(|(host, member)| member.zone == zone && host.up != super::hosts::Up::Running)
            .map(|(_, member)| member.host.get())
            .collect();
        let admitted: Vec<(u64, u64)> = (self.waves.log.borrow().admitted.iter())
            .filter(|(_, of, ..)| *of == zone.0)
            .map(|&(at, _, host, _)| (at, host))
            .collect();
        let walk = self.waves.walk.as_mut().expect("a walk");
        for (at, shard, served, owners, owner) in &read {
            let before = walk.served.insert(*at, *served);
            match (before, *served) {
                (Some(true), false) => walk.gaps.push((*shard, round, None)),
                (Some(false), true) => {
                    let open = walk.gaps.iter_mut().rev().find(|gap| gap.0 == *shard);
                    if let Some(gap) = open {
                        gap.2 = Some(round);
                    }
                }
                _ => {}
            }
            if owners.len() > 1 {
                walk.doubles.push((round, *shard, owners.clone()));
            }
            let last = walk.moves.iter().rev().find(|row| row.1 == *shard);
            if last.is_none_or(|row| row.2 != *owner) {
                walk.moves.push((round, *shard, *owner));
            }
        }
        let unserved: Vec<u32> = (read.iter())
            .filter(|(_, _, served, ..)| !served)
            .map(|&(_, shard, ..)| shard)
            .collect();
        for &(at, host) in admitted.iter().skip(walk.seen) {
            if !down.is_empty() || !unserved.is_empty() {
                walk.beside.push((at, host, down.clone(), unserved.clone()));
            }
        }
        walk.seen = admitted.len();
        walk.start = self.host_start;
    }

    pub(super) fn show_walk(
        &mut self,
        r: usize,
        survey: &crate::failover::zone_loop::plan::Survey,
    ) {
        if r != 0 || self.host_start == 0 || self.waves.walk.is_none() {
            return;
        }
        let round = self.round - self.host_start;
        let status = survey.status();
        let opens =
            (self.waves.records.get(&self.reconcilers[r].zone.0)).map_or(0, |record| record.opens);
        let counted: Vec<(u32, u64)> = (status.shards.iter())
            .filter_map(|row| Some((row.shard.get(), row.unserved?.counted_us / ROUND_US)))
            .collect();
        let gate = status
            .gate
            .as_ref()
            .map_or("gate null".to_string(), |read| {
                let release = read.release.as_ref();
                format!(
                    "gate {:?} {:?} hold_alarm {} unreleased {} rebuilt {} halt {:?} release {}",
                    read.state,
                    read.reason,
                    read.hold_alarm,
                    read.unreleased,
                    read.rebuilt,
                    read.halt,
                    release.map_or("null".to_string(), |held| format!(
                        "on_target {:?} canary_released {} color {} done {:?}",
                        held.on_target, held.canary_released, held.color.0, held.done
                    )),
                )
            });
        let classes = (self.waves.walk.as_ref()).map_or(Vec::new(), |walk| walk.classes.clone());
        let class = |shard: u32| {
            let held = classes.iter().find(|(of, _)| *of == shard);
            held.map_or("Served", |(_, class)| class.as_str())
                .to_owned()
        };
        let rows: Vec<String> = (status.shards.iter())
            .filter(|row| {
                row.state != crate::failover::zone_loop::status::ShardState::Protected
                    || row.blocker.is_some()
                    || class(row.shard.get()) != "Served"
            })
            .map(|row| {
                format!(
                    "s{} {:?} {:?} {}",
                    row.shard.get(),
                    row.state,
                    row.blocker,
                    class(row.shard.get())
                )
            })
            .collect();
        let decided = (self.reconcilers[r].zone_loop.as_ref())
            .and_then(|zone_loop| zone_loop.deployed())
            .filter(|outcome| !outcome.decisions.is_empty() || !outcome.admitted.is_empty())
            .map_or(String::new(), |outcome| {
                let admitted: Vec<(u64, u32)> = (outcome.admitted.iter())
                    .map(|action| (action.host.get(), action.shard.0.get()))
                    .collect();
                format!(
                    " | the tick decides {:?}, admits {admitted:?}, reads {:?} {:?}",
                    outcome.decisions, outcome.state, outcome.reason
                )
            });
        let line = format!(
            "{gate} warm_up {} rows [{}]",
            status.holds.warm_up,
            rows.join(", ")
        );
        let walk = self.waves.walk.as_mut().expect("a walk");
        for (shard, rounds) in counted {
            let held = walk
                .counts
                .iter_mut()
                .find(|row| (row.0, row.1) == (opens, shard));
            match held {
                Some(row) => row.2 = row.2.max(rounds),
                None => walk.counts.push((opens, shard, rounds)),
            }
        }
        if walk.opened && !status.holds.warm_up {
            walk.opened = false;
            let counts: Vec<String> = (status.shards.iter())
                .filter_map(|row| Some((row.shard.get(), row.unserved?.counted_us / ROUND_US)))
                .map(|(shard, rounds)| format!("s{shard} unserved {rounds}"))
                .collect();
            walk.first.push((
                round,
                format!("{} | {}", rows.join(", "), counts.join(", ")),
            ));
        }
        if line != walk.last || !decided.is_empty() {
            walk.shown.push(format!("{round:>5}  {line}{decided}"));
        }
        walk.last = line;
    }

    pub(super) fn control_record(&mut self, r: usize) {
        let zone = self.reconcilers[r].zone;
        let Some(zone_loop) = self.reconcilers[r].zone_loop.as_ref() else {
            return;
        };
        let (Some(outcome), Some(gate)) = (zone_loop.deployed(), zone_loop.gate()) else {
            return;
        };
        let record = self.waves.records.entry(zone.0).or_default();
        let later = |row: &crate::failover::rollout::Action| {
            let admitted = outcome.admitted.iter();
            row.release().is_some()
                && admitted
                    .into_iter()
                    .any(|action| action.shard.0 == row.shard.0)
        };
        record.log.retain(|row| !later(row));
        record.log.extend(&outcome.admitted);
        if self.waves.walk.is_some() {
            let ended: Vec<_> = gate.abandoned().map(|action| action.id).collect();
            record.log.retain(|row| !ended.contains(&row.id));
        }
        if let Some(handed) = zone_loop.handover() {
            record.handed = Some(handed);
        }
        let started = self.waves.controllers.get(&zone.0).and_then(|c| c.started);
        let finished = started == Some(COLORS.len() - 1) && outcome.state == State::Done;
        let unreleased: Vec<crate::failover::report::ExitOperation> =
            gate.unreleased().map(|action| action.id).collect();
        record.log.retain(|action| match action.release() {
            Some(_) => !finished,
            None => unreleased.contains(&action.id),
        });
    }

    /// The controller's turn before reconciler `r`'s actuation: it queues the
    /// release's first `Start` once the run has booted, and queues the `Start` of each later color once the gate's
    /// last outcome reads `Done`. On the wide wave it first sends [`PARTNER`]'s owner a planned restart of its own, and
    /// starts the first color once a report the loop read shows that exit.
    pub(super) fn control_wave(&mut self, r: usize) {
        use super::hosts::WaveCase;
        if self.config.scenario.hands_off().is_some() {
            self.control_handoff(r);
            if !self.behind_due(r) {
                return;
            }
        }
        let Some((hosts, case)) = self.config.scenario.wave() else {
            return;
        };
        let zone = self.reconcilers[r].zone;
        if self.walked(r)
            && let Some(zone_loop) = self.reconcilers[r].zone_loop.as_ref()
            && zone_loop.rebuilt().is_none()
        {
            return;
        }
        let booted = self.booted_all() && self.cells.iter().all(|cell| cell.acknowledged);
        let wide = case.is_none() && hosts > 1 && zone == self.cells[PARTNER].placement.zone;
        if booted && wide && !self.controller(zone).injected {
            self.inject(PARTNER);
            self.waves.controllers.entry(zone.0).or_default().injected = true;
        }
        let partner = self.topology.members[self.cells[PARTNER].holder].host.get();
        let shown = !wide || self.waves.log.borrow().exiting.contains(&partner);
        // The apart case: once the zone's gate reads the first color done, the owner of `APART` runs a planned restart
        // no gate admitted, and the second color starts once the report the loop read last shows that exit. The
        // controller sends the restart when [`Fleet::rising_at`] lists zero bring-ups for the cell and the cell's
        // recovery sweep has zero GETs in flight. The gate
        // reads the color done behind the bring-up of each tenure it restarted, and a gate planted to read it done
        // earlier leaves the controller waiting: a cell at the start of its bring-up has no route, and a restart
        // handed to the new tenure inside its bring-up ends it under its recovery's sweep.
        let apart = case == Some(WaveCase::Apart) && zone == self.cells[APART].placement.zone;
        let first_done = self.controller(zone).started == Some(0)
            && (self.reconcilers[r].zone_loop.as_ref())
                .and_then(|zone_loop| zone_loop.deployed())
                .is_some_and(|outcome| outcome.state == State::Done);
        let swept = self.restart_in_sweep
            || !(self.flights.iter()).any(|flight| {
                flight.at == APART && matches!(flight.purpose, super::Purpose::Sweep)
            });
        let risen = !self.rising_at(APART) && swept;
        if apart && first_done && !self.controller(zone).injected && risen {
            self.inject(APART);
            self.waves.controllers.entry(zone.0).or_default().injected = true;
        }
        let apart_host = self.topology.members[self.cells[APART].holder].host.get();
        let exiting_now =
            (self.waves.exiting_now.get(&zone.0)).is_some_and(|hosts| hosts.contains(&apart_host));
        let ready = !apart || (self.controller(zone).injected && exiting_now);
        let attempts: Vec<(usize, u32)> = (self.zone_cells(zone).into_iter())
            .map(|at| (at, self.record_now(at).attempts))
            .collect();
        let controller = self.waves.controllers.entry(zone.0).or_default();
        let zone_loop = self.reconcilers[r]
            .zone_loop
            .as_mut()
            .expect("an open loop");
        let done = zone_loop
            .deployed()
            .is_some_and(|outcome| outcome.state == State::Done);
        let opens = (self.waves.records.get(&zone.0)).map_or(0, |record| record.opens);
        let until_us = u64::MAX - u64::from(u32::MAX) + u64::from(opens);
        let granted = (zone_loop.gate().and_then(|gate| gate.installed()))
            .is_some_and(|(_, held)| held.until_us == until_us);
        controller.renew &= !granted;
        let next = match controller.started {
            None if booted && shown => Some(0),
            Some(at) if done && ready && at + 1 < COLORS.len() => Some(at + 1),
            Some(at) if controller.renew => Some(at),
            _ => None,
        };
        let Some(next) = next else {
            return;
        };
        let authorization = Authorization {
            wave: Wave {
                zone,
                color: COLORS[next],
            },
            target: DIGEST,
            until_us,
        };
        controller.sent += 1;
        let started = zone_loop.command(Command::Start {
            release: self.sealing.map_or_else(release, release_sealing),
            authorization,
            order: Order::of(STARTED_S + opens, controller.sent),
        });
        started.expect("the deploy phase queues the start");
        if controller.started == Some(next) {
            return;
        }
        controller.started = Some(next);
        controller.attempts = attempts;
        let round = self.round - self.host_start;
        (self.waves.log.borrow_mut().colors).push((round, zone.0, COLORS[next].0));
    }

    pub(super) fn sealed_for(
        &mut self,
        host: Host,
        mut bytes: Vec<u8>,
        read: Option<&crate::failover::report::HostReport>,
    ) -> Vec<u8> {
        let Some(schema) = self.sealing else {
            return bytes;
        };
        let restarted = |log: &WaveLog| log.restarted.iter().any(|&(_, on, ..)| on == host.get());
        let Some(report) = read.filter(|_| restarted(&self.waves.log.borrow())) else {
            return bytes;
        };
        self.waves.log.borrow_mut().resealed += 1;
        if schema == crate::failover::report::READS.1 {
            let writer = (host, &super::hosts::host_key(host), report.writer.boot);
            let slot = (report.sequence, report.sealed_at_us);
            use crate::failover::report::{ENTRY_11, form_tests::sealed_as};
            return sealed_as::<ENTRY_11>(11, writer, &report.host, &report.entries, slot);
        }
        bytes[4..6].copy_from_slice(&schema.to_be_bytes());
        bytes
    }

    /// `behind_due` returns true only for [`Scenario::HandoffWave`], and only when a released transfer in reconciler
    /// `r`'s zone is at least [`BEHIND_ROUNDS`] rounds old.
    fn behind_due(&self, r: usize) -> bool {
        let zone = self.reconcilers[r].zone.0;
        let round = self.round - self.host_start;
        let behind = matches!(self.config.scenario, Scenario::HandoffWave { .. });
        let log = self.waves.log.borrow();
        let mut released = log.released.iter().filter(|row| row.zone == zone);
        behind && released.any(|row| round >= row.round + BEHIND_ROUNDS)
    }

    /// The planned handoff's controller before reconciler `r`'s actuation: once every owner has acknowledged its
    /// workload and every zone has left its warm-up, it queues a `Handoff` of
    /// [`HANDED`](super::hosts::HANDED) at its record's tenure on each tick until the gate's outcome admits it.
    fn control_handoff(&mut self, r: usize) {
        let scenario = self.config.scenario;
        let fault = scenario.handoff_fault();
        let zone = self.reconcilers[r].zone;
        let booted = self.booted_all() && self.cells.iter().all(|cell| cell.acknowledged);
        let record = self.record_now(super::hosts::HANDED);
        let controller = self.waves.controllers.entry(zone.0).or_default();
        let zone_loop = self.reconcilers[r]
            .zone_loop
            .as_mut()
            .expect("an open loop");
        let admitted = (zone_loop.deployed()).is_some_and(|outcome| {
            (outcome.decisions.iter()).any(|decision| {
                matches!(decision, Decision::Admitted(action) if action.id == handoff_id())
            })
        });
        controller.handed |= admitted;
        // A fault cell's controller abandons a handoff that resumed in place, so the gate admits no retry of it.
        let resumed = (zone_loop.deployed()).is_some_and(|outcome| {
            outcome.state == State::Held && outcome.reason == Some(Reason::Resumed)
        });
        if fault.is_some() && controller.handed && resumed && !controller.abandoned {
            controller.abandoned = true;
            let abandoned = zone_loop.command(Command::Abandon { id: handoff_id() });
            abandoned.expect("the deploy phase queues the abandon");
        }
        let since = self.round - self.host_start;
        let early = matches!(scenario, Scenario::HandoffWave { round } if since < u64::from(round));
        if controller.handed || !booted || early {
            return;
        }
        let queued = zone_loop.command(Command::Handoff {
            id: handoff_id(),
            shard: record.shard,
            generation: record.generation,
            attempts: record.attempts,
        });
        queued.expect("the deploy phase queues the handoff");
    }

    /// Opens the neighbours' window over a handed transfer once the outgoing owner's tenure of cell `at` took the
    /// request: a loss of `at` alone that ends once another tenure serves it (`Ends::Takeover`), whose drawn GETs go to
    /// every other serving shard, and one GET more for each other shard of the outgoing host, at a down round no other
    /// GET of that shard's window takes, so the outgoing host's other shards take requests during the handoff. Each
    /// GET's round and object is a recorded decision.
    pub(super) fn open_handoff_window(
        &mut self,
        live: &mut Live<'_>,
    ) -> Result<(), super::Stopped> {
        use super::draws::{self, Tag};
        let Some(at) = self.waves.window.take() else {
            return Ok(());
        };
        self.open_loss(live, vec![at], super::hosts::Ends::Takeover)?;
        // The ended form sets every agent's restart grace to `HANDOFF_GRACE_ROUNDS` rounds, as `Fleet::hand_off` does;
        // `Plant::UnscaledGrace` keeps the production grace.
        if self.config.scenario.hands_off() == Some(true) {
            let unscaled = self.config.planted_at(super::Plant::UnscaledGrace, at);
            self.planted |= unscaled;
            let grace = super::hosts::HANDOFF_GRACE_ROUNDS * ROUND_US;
            for host in self.hosts.iter_mut().filter(|_| !unscaled) {
                if let Some(agent) = host.agent.as_mut() {
                    agent.set_restart_grace(grace);
                }
            }
        }
        let holder = self.cells[at].holder;
        let loss = self.losses.last().expect("the window's loss");
        let beside: Vec<usize> = (loss.episode.before.iter())
            .map(|sampled| sampled.at)
            .filter(|&other| self.cells[other].holder == holder)
            .collect();
        let mut draws = self.draws.take().expect("the run's decisions");
        let mut drawn = Vec::new();
        let mut draw = |fleet: &Self| -> Result<(), super::draws::Refusal> {
            let loss = fleet.losses.last().expect("the window's loss");
            for &other in &beside {
                let taken: Vec<u64> = (loss.episode.due.iter())
                    .filter(|due| due.at == other)
                    .map(|due| due.round)
                    .collect();
                let rounds: Vec<u64> = (0..super::DOWN_ROUNDS)
                    .filter(|round| !taken.contains(round))
                    .collect();
                let round = draws.value(draws::ROUND, Tag::Round, &rounds)?;
                let invalidated = &fleet.cells[other].invalidated;
                let objects: Vec<u64> = (1..=fleet.config.shape.objects)
                    .filter(|n| !invalidated.contains(n))
                    .map(u64::from)
                    .collect();
                let n = draws.value(draws::OBJECT, Tag::Object, &objects)? as u8;
                drawn.push(super::Due {
                    round,
                    at: other,
                    n,
                });
            }
            Ok(())
        };
        let drew = draw(self);
        self.draws = Some(draws);
        drew.map_err(super::Stopped::Choice)?;
        for due in &drawn {
            let shard = self.cells[due.at].placement.shard.get();
            (self.log.arrivals).push((due.round, shard, due.n));
        }
        let loss = self.losses.last_mut().expect("the window's loss");
        loss.episode.due.extend(drawn);
        Ok(())
    }

    /// Ends the tenure of each admitted transfer's outgoing owner whose serving duties stopped on it, once the shard
    /// record names the target owner, in the order `Fleet::hand_off` takes for the scripted episode: the zone's hosts
    /// read the record the transfer wrote, then the fleet tears the outgoing owner down through `serve::teardown`.
    /// The target's wait then reads its role and restarts the shard (`Fleet::rerun_changed`). A stopped tenure whose
    /// host is paused waits for the resume, as `Fleet::tear_down_ended` leaves one: a paused host's process runs
    /// no teardown.
    pub(super) fn end_transferred(&mut self, live: &mut Live<'_>) {
        if self.config.scenario.hands_off().is_none() {
            return;
        }
        let round = self.round - self.host_start;
        let count = self.waves.log.borrow().transfers.len();
        for index in 0..count {
            let transfer = self.waves.log.borrow().transfers[index];
            let Some(at) = (0..self.cells.len())
                .find(|&at| self.cells[at].placement.shard.get() == transfer.shard)
            else {
                continue;
            };
            let stopped = (live[at].as_ref())
                .is_some_and(|serving| serving.duty_exit == Some(crate::host::Exit::Stopped));
            if transfer.stopped.is_some()
                || !stopped
                || !self.stepping(at)
                || self.record_now(at).owner.get() != transfer.to
            {
                continue;
            }
            self.reread_hosts(at);
            let serving = live[at].take().expect("the stopped tenure");
            let tenure = serving.tenure;
            // The outgoing owner's process is over once the teardown returned its parts, and no next
            // incarnation of it is queued: its supervisor reads the end there. A kept owner's process runs on.
            // The cell's holder is still that owner here, ahead of the target-dies cell's change of it.
            let holder = self.cells[at].holder;
            if self.tear_down(at, serving) {
                self.end_process(holder, at, &crate::host::Exit::Stopped);
            }
            self.release_watches(at);
            self.waves.log.borrow_mut().transfers[index].stopped = Some((round, tenure));
            // In the target-dies cell the target holds the shard from the transfer on, so its crash loses the shard
            // and the outgoing host may wait for it as the standby a designation names.
            let dies = self.config.scenario.handoff_fault()
                == Some(super::handoff_faults::HandoffFault::TargetDies)
                && self.waves.fault.borrow().armed.is_some();
            if let Some(member) = self.member_of(crate::failover::sim::host(transfer.to))
                && dies
            {
                self.cells[at].holder = member;
            }
        }
    }

    /// Whether every zone's wave has ended, in a wave scenario: its controller started the release's last color and
    /// its gate's last outcome reads `Done`, or its gate halted and a later tick of its loop sealed a status that
    /// shows the halt. In the planned handoff, every zone's gate admitted the handoff and reads `Idle` once it
    /// verified it, or halted in the same way, and a store-down cell's outage has ended. Every other scenario reads
    /// settled.
    pub(super) fn waves_settled(&self) -> bool {
        if !self.config.scenario.plans() {
            return true;
        }
        if let Some(walk) = self.waves.walk.as_ref() {
            return self.round.saturating_sub(self.host_start) >= walk.until;
        }
        let halted = |actor: &super::reconcile::ReconcilerActor, state: Option<State>| {
            state == Some(State::Halted) && self.waves.halted.contains(&actor.zone.0)
        };
        let behind = matches!(self.config.scenario, Scenario::HandoffWave { .. });
        if self.config.scenario.hands_off().is_some() && !behind {
            // A store-down cell's run lasts until its outage has ended.
            if super::handoff_faults::down_open(&self.waves.fault) {
                return false;
            }
            return (self.reconcilers.iter()).all(|actor| {
                let handed = (self.waves.controllers.get(&actor.zone.0)).is_some_and(|c| c.handed);
                let state = (actor.zone_loop.as_ref())
                    .and_then(|l| l.deployed())
                    .map(|outcome| outcome.state);
                (handed && state == Some(State::Idle)) || halted(actor, state)
            });
        }
        (self.reconcilers.iter()).all(|actor| {
            let started = self.waves.controllers.get(&actor.zone.0);
            let last = started.is_some_and(|c| c.started == Some(COLORS.len() - 1));
            let state = (actor.zone_loop.as_ref())
                .and_then(|l| l.deployed())
                .map(|outcome| outcome.state);
            let refused = started.is_some_and(|c| c.refused);
            (last && state == Some(State::Done)) || halted(actor, state) || refused
        })
    }

    /// Notes that the status part `zone`'s loop just sealed shows its gate halted, which a halted wave's settle waits
    /// for: the alarm oracle then reads the halt from a sealed status of the run.
    pub(super) fn note_halt(
        &mut self,
        zone: crate::failover::standbys::Zone,
        part: &crate::failover::report::status::ZonePart,
    ) {
        if part.gate_state == Some(State::Halted) {
            self.waves.halted.insert(zone.0);
        }
    }

    fn controller(&mut self, zone: crate::failover::standbys::Zone) -> &mut Controller {
        self.waves.controllers.entry(zone.0).or_default()
    }

    /// Sends the owner of cell `at` a planned restart that no gate admitted, sealed under its host's request key and
    /// bound to its record's tenure, with a sequence below every sequence the zone's deploy phase sends.
    fn inject(&self, at: usize) {
        use crate::failover::planned::{Kind, PlannedRequest, Sequence, encode};
        let sweeping = (self.flights.iter())
            .any(|flight| flight.at == at && matches!(flight.purpose, super::Purpose::Sweep));
        assert!(
            !sweeping || self.restart_in_sweep,
            "cell {at} takes a restart no gate admitted while a GET of its recovery sweep is in flight"
        );
        let record = self.record_now(at);
        let request = PlannedRequest {
            kind: Kind::Restart,
            operation: crate::failover::report::ExitOperation::new([0xA5; 16])
                .expect("a nonzero operation"),
            sequence: Sequence::of(0, 1),
            shard: record.shard,
            generation: record.generation,
            attempts: record.attempts,
            owner: record.owner,
            deadline_us: NonZeroU32::new(DEADLINE_US).expect("a nonzero deadline"),
        };
        let key = RequestKey::derive(&super::hosts::host_key(record.owner));
        let mut sink = self.sink().expect("a wave scenario's sink");
        sink.dropped = false;
        let delivery = sink.deliver(record.owner, &encode(&request, &key));
        assert_eq!(
            delivery,
            Delivery::Delivered,
            "the partner's restart reaches it"
        );
    }

    /// Reads what reconciler `r`'s last deploy phase did over `survey`, the tick it actuated: each admission, with the
    /// wave checks' inputs read at it, each change of its gate's state, the admitted restarts that restarted their
    /// shard, and each color its gate read done.
    ///
    /// A host is in flight at an admission while an admission of it in the zone has yet to restart its shard, its
    /// shard record reading the attempt count it had at the admission, while the new tenure of such a restart on
    /// that host is still in its bring-up, or while the report the loop read last shows an exit in progress or an
    /// active roll on one of its entries. The shard records the check reads are the store's at the admission.
    pub(super) fn log_wave(&mut self, r: usize, survey: &crate::failover::zone_loop::plan::Survey) {
        if !self.config.scenario.plans() {
            return;
        }
        self.show_walk(r, survey);
        let zone = self.reconcilers[r].zone;
        let round = self.round - self.host_start;
        let cells = self.zone_cells(zone);
        let records: Vec<(usize, crate::failover::records::ShardRecord)> = (cells.iter())
            .map(|&at| (at, self.record_now(at)))
            .collect();
        if let Ok(view) = &survey.observation().zone {
            let mut log = self.waves.log.borrow_mut();
            for seen in &view.hosts {
                let host = seen.entry.host.get();
                let behind = (log.restarted.iter()).any(|&(of, on, ..)| (of, on) == (zone.0, host));
                let row = seen
                    .report
                    .as_ref()
                    .map(|report| (zone.0, host, report.schema));
                if let Some(row) = row.filter(|row| behind && !log.schemas.contains(row)) {
                    log.schemas.push(row);
                }
            }
        }
        for (host, at) in self.waves.latch(zone.0, &records) {
            let shard = self.cells[at].placement.shard.get();
            // A record that moved to another owner is a takeover of the admitted shard, which restarted nothing on
            // the admitted host.
            let stayed =
                (records.iter()).any(|(cell, record)| *cell == at && record.owner.get() == host);
            if stayed {
                (self.waves.log.borrow_mut().restarted).push((zone.0, host, shard, round));
                self.waves.loading.push((zone.0, host, at));
            }
        }
        // A restart's warm load ends with its cell's bring-up, whichever zone's loop ticks.
        let loading = std::mem::take(&mut self.waves.loading);
        self.waves.loading = (loading.into_iter())
            .filter(|&(_, _, at)| self.rising_at(at))
            .collect();
        // The admitted restarts whose shard the report the loop read shows held or refused on the admitted host, by
        // the gate's own predicate of a refused restart (`unhealthy` in `failover/rollout/grade.rs`): a hold, or a
        // refused recovery but one of kind `fresh` on an entry that names no tenure and reads the phase `Starting`,
        // on which the gate does not halt.
        let held: Vec<u32> = match &survey.observation().zone {
            Ok(view) => (self.waves.pending.iter())
                .filter(|(of, ..)| *of == zone.0)
                .filter_map(|&(_, host, at, _)| {
                    use crate::failover::report::{Hold, Phase, RecoveryKind, RecoveryOutcome};
                    let shard = self.cells[at].placement.shard;
                    let report = (view.hosts.iter())
                        .find(|seen| seen.entry.host.get() == host)
                        .and_then(|seen| seen.report.as_ref())?;
                    let refused = report.entries.iter().any(|entry| {
                        let untenured_fresh = entry.recovery.kind == Some(RecoveryKind::Fresh)
                            && entry.tenure.is_none();
                        let starting = entry.phase == Some(Phase::Starting);
                        entry.shard == shard
                            && (entry.hold == Some(Hold::Held)
                                || (entry.recovery.outcome == Some(RecoveryOutcome::Refused)
                                    && !(untenured_fresh && starting)))
                    });
                    refused.then_some(shard.get())
                })
                .collect(),
            Err(_) => Vec::new(),
        };
        let exiting: Vec<u64> = match &survey.observation().zone {
            Ok(view) => (view.hosts.iter())
                .filter(|host| {
                    host.report.as_ref().is_some_and(|report| {
                        report.entries.iter().any(|entry| {
                            let exit = entry.exit.as_ref().is_some_and(|exit| {
                                !matches!(
                                    exit.status,
                                    crate::failover::report::ExitStatus::Exited
                                        | crate::failover::report::ExitStatus::Resumed(_)
                                )
                            });
                            exit || entry.roll_active == Some(true)
                        })
                    })
                })
                .map(|host| host.entry.host.get())
                .collect(),
            Err(_) => Vec::new(),
        };
        let Some(outcome) = (self.reconcilers[r].zone_loop.as_ref()).and_then(|l| l.deployed())
        else {
            return;
        };
        let outcome = outcome.clone();
        self.waves.exiting_now.insert(zone.0, exiting.clone());
        let mut armed = Vec::new();
        let wave_log = self.waves.log.clone();
        let mut log = wave_log.borrow_mut();
        for (decision, detail) in outcome.decisions.iter().zip(&outcome.details) {
            if let Decision::Refused(reason) = decision {
                log.refusals.push((round, zone.0, *reason, *detail));
                let wave = self.config.scenario.wave().is_some();
                self.waves.controllers.entry(zone.0).or_default().refused |= wave;
            }
        }
        if let Ok(view) = &survey.observation().zone {
            for index in 0..log.transfers.len() {
                let transfer = log.transfers[index];
                let status = (view.hosts.iter())
                    .find(|seen| seen.entry.host.get() == transfer.from)
                    .and_then(|seen| seen.report.as_ref())
                    .and_then(|report| {
                        (report.entries.iter())
                            .find(|entry| entry.shard.get() == transfer.shard)
                            .and_then(|entry| entry.exit)
                    })
                    .map(|exit| exit.status);
                let last = (log.exits.iter().rev())
                    .find(|(_, of, _)| *of == transfer.shard)
                    .map(|(_, _, status)| *status);
                if let Some(status) = status.filter(|status| Some(*status) != last) {
                    log.exits.push((round, transfer.shard, status));
                }
                let stored = (records.iter())
                    .map(|(_, record)| record)
                    .find(|record| record.shard.get() == transfer.shard);
                let recovered = stored.and_then(|record| {
                    let report = (view.hosts.iter())
                        .find(|seen| seen.entry.host.get() == transfer.to)
                        .and_then(|seen| seen.report.as_ref())?;
                    let entry = crate::failover::rollout::grade::owner_entry(report, record)?;
                    let tenure = crate::oracle::Tenure {
                        g: record.generation.get(),
                        a: u64::from(record.attempts) * 2,
                    };
                    Some((round, tenure, entry.recovery.kind?, entry.recovery.outcome))
                });
                if transfer.recovered.is_none() {
                    log.transfers[index].recovered = recovered;
                }
            }
        }
        let partnered = outcome.reason.is_some_and(|reason| {
            matches!(
                reason,
                crate::failover::rollout::Reason::StandbyInFlight
                    | crate::failover::rollout::Reason::OwnerInFlight
            )
        });
        if partnered {
            log.partnered.push(round);
        }
        let halted = outcome.state == State::Halted
            && outcome.reason == Some(crate::failover::rollout::Reason::RestartRefused);
        for shard in held.into_iter().filter(|_| !halted) {
            if !log
                .unhalted
                .iter()
                .any(|&(_, of, at)| (of, at) == (zone.0, shard))
            {
                log.unhalted.push((round, zone.0, shard));
            }
        }
        for host in &exiting {
            if !log.exiting.contains(host) {
                log.exiting.push(*host);
            }
        }
        for decision in &outcome.decisions {
            if let Decision::Refused(reason) = decision {
                self.waves.refused.borrow_mut().push(RefusedCommand {
                    round,
                    zone: zone.0,
                    reason: *reason,
                    outcome: (outcome.state, outcome.reason),
                });
            }
        }
        for action in &outcome.admitted {
            let shard = action.shard.0;
            let host = action.host.get();
            // The hosts that an admitted restart holds: the restarts yet to restart their shard, then the ones whose
            // load is in progress.
            let waiting = (self.waves.pending.iter()).map(|&(of, held, ..)| (of, held));
            let loading = (self.waves.loading.iter()).map(|&(of, held, _)| (of, held));
            let mut flight: Vec<u64> = waiting
                .chain(loading)
                .filter(|(of, _)| *of == zone.0)
                .map(|(_, held)| held)
                .chain(exiting.iter().copied())
                .chain([host])
                .collect();
            flight.sort_unstable();
            flight.dedup();
            let flying = |at: crate::failover::records::Host| flight.contains(&at.get());
            let together = (records.iter())
                .find(|(_, record)| flying(record.owner) && record.standby.is_some_and(flying));
            if let Some((_, record)) = together {
                (log.together).push((round, record.shard.get(), flight.clone()));
            }
            for (cell, record) in records
                .iter()
                .filter(|(_, record)| record.owner == action.host)
            {
                let live = record.standby.is_some_and(|standby| {
                    let up = self
                        .member_of(standby)
                        .is_some_and(|member| self.hosts[member].up == super::hosts::Up::Running);
                    up && self.volume_now(*cell).enrolled(standby).is_some()
                });
                if !live {
                    (log.unprotected).push((round, host, record.shard.get()));
                }
            }
            let color = (self.member_of(action.host)).and_then(|member| {
                let partition = self.topology.members[member].partition.0;
                COLORS.iter().position(|c| u32::from(c.0) == partition)
            });
            let at = (cells.iter().copied())
                .find(|&at| self.cells[at].placement.shard == shard)
                .expect("an admitted shard of the zone");
            let met = self.waves.admit(zone.0, action, at, color);
            for other in met.early {
                let other = self.cells[other].placement.shard.get();
                (log.early).push((round, zone.0, shard.get(), other));
            }
            if let Some(other) = met.load {
                let other = self.cells[other].placement.shard.get();
                (log.loads).push((round, host, other, shard.get()));
            }
            (log.admitted).push((round, zone.0, host, shard.get()));
            if let crate::failover::rollout::ActionKind::Transfer { target } = action.kind {
                log.admissions.push(*action);
                let target_state = (survey.observation().zone.as_ref().ok())
                    .and_then(|view| view.hosts.iter().find(|seen| seen.entry.host == target))
                    .map(|seen| seen.entry.state);
                (log.transfers).push(Transfer {
                    round,
                    shard: shard.get(),
                    from: host,
                    to: target.get(),
                    target_state,
                    handed: None,
                    stopped: None,
                    recovered: None,
                });
            }
        }
        for index in 0..log.transfers.len() {
            let transfer = log.transfers[index];
            let taken = (log.handed.iter()).any(|handed| {
                handed.taken && (handed.host, handed.shard) == (transfer.from, transfer.shard)
            });
            if transfer.handed.is_some() || !taken {
                continue;
            }
            log.transfers[index].handed = Some(round);
            self.waves.window = (cells.iter().copied())
                .find(|&at| self.cells[at].placement.shard.get() == transfer.shard);
            if self.config.scenario.hands_off() == Some(true) {
                let shard = Shard::new(transfer.shard).expect("a nonzero shard");
                let target = crate::failover::sim::host(transfer.to);
                self.waves.ends.set(Some((shard, target)));
            }
            if let Some(at) = self.waves.window {
                armed.push((
                    at,
                    crate::failover::sim::host(transfer.from),
                    crate::failover::sim::host(transfer.to),
                ));
            }
        }
        // What the tick read of each transfer's shard record, the tick's own admission included: the owner and the
        // attempt count of the record its survey read.
        for index in 0..log.transfers.len() {
            let shard = log.transfers[index].shard;
            let read = (survey.observation().zone.as_ref().ok())
                .and_then(|view| view.shards.iter().find(|seen| seen.shard.get() == shard))
                .and_then(|seen| seen.records.as_ref().ok()?.as_ref())
                .map(|records| (records.record.owner.get(), records.record.attempts));
            let last = (log.owners.iter().rev())
                .find(|(_, of, ..)| *of == shard)
                .map(|&(_, _, owner, attempts)| (owner, attempts));
            if let Some((owner, attempts)) = read.filter(|read| Some(*read) != last) {
                log.owners.push((round, shard, owner, attempts));
            }
        }
        // The transfers the zone's gate lists unreleased after this tick, each with its target and the round of the
        // tick that first listed it. A transfer the tick before listed and this one does not left flight.
        let gate = (self.reconcilers[r].zone_loop.as_ref()).and_then(|zone_loop| zone_loop.gate());
        let transfers = (gate.into_iter().flat_map(|gate| gate.unreleased()))
            .filter(|action| crate::failover::rollout::grade::target(action).is_some());
        log.unreleased.retain(|(of, _)| *of != zone.0);
        log.unreleased
            .extend(transfers.map(|action| (zone.0, *action)));
        let before = self.waves.flying.remove(&zone.0).unwrap_or_default();
        let flying: BTreeMap<u32, (u64, u64)> = (gate.into_iter())
            .flat_map(|gate| gate.unreleased())
            .filter_map(|action| match action.kind {
                crate::failover::rollout::ActionKind::Transfer { target } => {
                    let shard = action.shard.0.get();
                    let listed = before.get(&shard).map_or(round, |&(_, listed)| listed);
                    Some((shard, (target.get(), listed)))
                }
                crate::failover::rollout::ActionKind::Restart { .. } => None,
            })
            .collect();
        let abandoned = (self.waves.controllers.get(&zone.0)).is_some_and(|c| c.abandoned);
        for (&shard, &(to, admitted)) in &before {
            if !flying.contains_key(&shard) && !abandoned {
                log.released.push(Released {
                    round,
                    zone: zone.0,
                    shard,
                    to,
                    admitted,
                });
            }
        }
        self.waves.flying.insert(zone.0, flying);
        let reason = outcome.reason.map(|reason| format!("{reason:?}"));
        let last = (log.states.iter().rev()).find(|(_, of, ..)| *of == zone.0);
        let changed =
            last.is_none_or(|(_, _, state, was)| (*state, was) != (outcome.state, &reason));
        // The restarts of a color are read once, at the first `Done` outcome since the controller started it. The
        // gate reports each color done with the same state and reason, so a color it reads done on the tick that
        // started it changes no state.
        let controller = self.waves.controllers.get(&zone.0);
        let started = controller.and_then(|c| c.started);
        let unread = controller.is_some_and(|c| c.checked != started);
        if unread && outcome.state == State::Done {
            let color = started.map(|at| COLORS[at]);
            for (at, record) in &records {
                let member = self.member_of(record.owner);
                let partition = member.map(|member| self.topology.members[member].partition.0);
                let ours = color.is_some_and(|color| partition == Some(u32::from(color.0)));
                let before = (controller.into_iter())
                    .flat_map(|c| c.attempts.iter())
                    .find(|(cell, _)| cell == at)
                    .map(|&(_, attempts)| attempts);
                if ours && before.is_some_and(|before| record.attempts <= before) {
                    let color = color.map_or(0, |color| color.0);
                    (log.unrestarted).push((round, zone.0, color, record.shard.get()));
                }
            }
        }
        if changed {
            (log.states).push((round, zone.0, outcome.state, reason));
        }
        drop(log);
        if unread
            && outcome.state == State::Done
            && let Some(controller) = self.waves.controllers.get_mut(&zone.0)
        {
            controller.checked = started;
        }
        for (at, from, to) in armed {
            self.arm_fault(at, from, to);
        }
    }
}

/// The first wave check `report`'s wave log breaks, in this order: a color its zone's gate read done while a shard of
/// its hosts kept its attempt count ([`WAVE_UNRESTARTED`](super::oracles::WAVE_UNRESTARTED)), an admission of a host
/// whose earlier admitted restart had yet to restart its shard or to end its new tenure's bring-up
/// ([`WAVE_ONE_LOAD`](super::oracles::WAVE_ONE_LOAD)),
/// an admission with a shard's owner host and standby host in flight together
/// ([`WAVE_APART`](super::oracles::WAVE_APART)), an admission of a host that owned a shard with no live standby
/// holding an enrolled pair ([`WAVE_UNPROTECTED`](super::oracles::WAVE_UNPROTECTED)), a deploy phase that read an
/// admitted restart held or refused while its gate did not halt
/// ([`WAVE_REFUSAL_UNHALTED`](super::oracles::WAVE_REFUSAL_UNHALTED)), an admitted restart before the checkpoint
/// of a new tenure it waits for ([`WAVE_EARLY`](super::oracles::WAVE_EARLY)), and a released transfer whose target
/// took its shard over ([`WAVE_RELEASED_TAKEOVER`](super::oracles::WAVE_RELEASED_TAKEOVER)): the hosts' takeover
/// log holds a takeover of the shard by the transfer's target that acquired its tenure, logged after the round of
/// the transfer's admission and no later than the round of its release. The log is that of any scenario whose
/// duties take planned requests, the deploy waves and the planned handoffs alike.
pub(crate) fn checked(report: &super::Report) -> Option<super::Verdict> {
    use super::oracles::{WAVE_APART, WAVE_ONE_LOAD, WAVE_UNRESTARTED};
    let log = &report.waves;
    if let Some((round, zone, color, shard)) = log.unrestarted.first() {
        let at = format!("round {round} zone {zone} color {color} shard {shard}");
        return Some(super::Verdict::Fail(WAVE_UNRESTARTED, at));
    }
    if let Some((round, host, earlier, shard)) = log.loads.first() {
        let at = format!("round {round} host {host} shards {earlier} and {shard}");
        return Some(super::Verdict::Fail(WAVE_ONE_LOAD, at));
    }
    if let Some((round, shard, flight)) = log.together.first() {
        let at = format!("round {round} shard {shard} in flight {flight:?}");
        return Some(super::Verdict::Fail(WAVE_APART, at));
    }
    if let Some((round, host, shard)) = log.unprotected.first() {
        let at = format!("round {round} host {host} shard {shard}");
        return Some(super::Verdict::Fail(super::oracles::WAVE_UNPROTECTED, at));
    }
    if let Some((round, zone, shard)) = log.unhalted.first() {
        let at = format!("round {round} zone {zone} shard {shard}");
        return Some(super::Verdict::Fail(
            super::oracles::WAVE_REFUSAL_UNHALTED,
            at,
        ));
    }
    if let Some((round, zone, shard, earlier)) = log.early.first() {
        let at = format!("round {round} zone {zone} shard {shard} before shard {earlier}");
        return Some(super::Verdict::Fail(super::oracles::WAVE_EARLY, at));
    }
    let taken = log.released.iter().find_map(|released| {
        let attempt = (report.hosts.takeovers.iter()).find(|attempt| {
            attempt.shard == released.shard
                && attempt.host == released.to
                && attempt.refused.is_none()
                && attempt.round > released.admitted
                && attempt.round <= released.round
        })?;
        let Released {
            round, zone, shard, ..
        } = released;
        let (host, taken) = (attempt.host, attempt.round);
        Some(format!(
            "round {round} zone {zone} shard {shard} taken over by host {host} at round {taken}"
        ))
    });
    if let Some(at) = taken {
        return Some(super::Verdict::Fail(
            super::oracles::WAVE_RELEASED_TAKEOVER,
            at,
        ));
    }
    None
}

/// The wave scenario's witnesses: every admitted restart restarted its shard, every zone admitted a restart and the
/// run at least two, one host restarted two of its shards in turn, every zone's controller started the release's
/// second color, every zone's gate read `Done` last, and on the wide wave a zone's gate read a partner of a
/// candidate in flight. In the refused case zone 1's gate halts, so the restart and done witnesses read the other
/// zones. In the retried case zone 1's second admission names its first one's host and shard, its gate held for a
/// resumed exit at a round after the first admission's and before the second's, and the shard had not restarted when
/// the second was admitted. That the second admission is the first one's retry is the rows' judgment, which reads
/// the gate's `retry` field: while the first admission's tenure stands, a second admission that is no retry is a
/// load of its host, and [`checked`] fails it ahead of this witness.
pub(crate) fn witnesses(report: &super::Report) -> Vec<(bool, &'static str)> {
    use super::hosts::{
        COLOR_ADVANCED, PARTNER_IN_FLIGHT, SERIAL_RESTARTS, WAVE_ADMISSIONS, WAVE_DONE,
        WAVE_RESTARTS,
    };
    let log = &report.waves;
    let hosts = (report.config.scenario.wave()).map_or(1, |(hosts, _)| hosts);
    let zones = report.config.shape.zones;
    let admitted_in = |zone: u16| log.admitted.iter().any(|&(_, of, ..)| of == zone);
    let restarted = |&(_, zone, host, shard): &(u64, u16, u64, u32)| {
        (log.restarted.iter()).any(|&(of, by, at, _)| (of, by, at) == (zone, host, shard))
    };
    let serial = (log.admitted.iter()).any(|&(_, zone, host, shard)| {
        (log.admitted.iter()).any(|&(_, of, by, other)| (of, by) == (zone, host) && other != shard)
    });
    let advanced = (1..=zones).all(|zone| {
        (log.colors.iter()).any(|&(_, of, color)| of == zone && color == COLORS[COLORS.len() - 1].0)
    });
    let done = |zone: u16| {
        let last = (log.states.iter().rev()).find(|(_, of, ..)| *of == zone);
        last.is_some_and(|(_, _, state, _)| *state == State::Done)
    };
    use super::hosts::{WAVE_HALTED_REFUSED, WAVE_HELD_UNPROTECTED, WaveCase};
    let case = (report.config.scenario.wave()).and_then(|(_, case)| case);
    let state_of = |zone: u16, wanted: State, reasons: &[&str]| {
        (log.states.iter()).position(|(_, of, state, reason)| {
            *of == zone
                && *state == wanted
                && reason.as_deref().is_some_and(|r| reasons.contains(&r))
        })
    };
    if case == Some(WaveCase::Refused) {
        // Zone 1's gate halts on its refused restart; every restart a gate admitted outside zone 1 restarted.
        let elsewhere = (log.admitted.iter()).filter(|&&(_, zone, ..)| zone != 1);
        return vec![
            (
                state_of(1, State::Halted, &["RestartRefused"]).is_some(),
                WAVE_HALTED_REFUSED,
            ),
            (
                (2..=zones).all(admitted_in) && elsewhere.clone().all(restarted),
                WAVE_RESTARTS,
            ),
            ((2..=zones).all(done), WAVE_DONE),
        ];
    }
    let mut witnesses = vec![
        (
            !log.admitted.is_empty() && log.admitted.iter().all(restarted),
            WAVE_RESTARTS,
        ),
        (
            log.admitted.len() >= 2 && (1..=zones).all(admitted_in),
            WAVE_ADMISSIONS,
        ),
        (serial, SERIAL_RESTARTS),
        (advanced, COLOR_ADVANCED),
        ((1..=zones).all(done), WAVE_DONE),
    ];
    if hosts > 1 {
        witnesses.push((!log.partnered.is_empty(), PARTNER_IN_FLIGHT));
    }
    if case == Some(WaveCase::Unenrolled) {
        // Zone 1's gate held for the unprotected shard before it admitted anything.
        let held = state_of(1, State::Held, &UNPROTECTED_HOLDS);
        let admitting = (log.states.iter())
            .position(|(_, of, state, _)| *of == 1 && *state == State::Admitting);
        let before = held.is_some_and(|held| admitting.is_none_or(|first| held < first));
        witnesses.push((before, WAVE_HELD_UNPROTECTED));
    }
    if case == Some(WaveCase::Retried) {
        // Zone 1's second admission was of its first one's host and shard, its gate held for a resumed exit at a
        // round between the two, and the shard restarted only after the second.
        let mut admitted = (log.admitted.iter()).filter(|&&(_, zone, ..)| zone == 1);
        let retried = (admitted.next().zip(admitted.next())).is_some_and(|(first, next)| {
            (first.2, first.3) == (next.2, next.3)
                && (log.states.iter()).any(|(round, of, state, reason)| {
                    *of == 1
                        && *state == State::Held
                        && reason.as_deref() == Some("Resumed")
                        && first.0 < *round
                        && *round < next.0
                })
                && !(log.restarted.iter()).any(|&(zone, host, shard, round)| {
                    (zone, host, shard) == (1, first.2, first.3) && round <= next.0
                })
        });
        witnesses.push((retried, super::hosts::WAVE_RETRIED));
    }
    witnesses
}

/// `behind_witnesses` returns the handoff witnesses unchanged when `log.transfers` is empty.
/// Otherwise, `behind_witnesses` checks restarts for admissions after the first transfer's round.
pub(crate) fn behind_witnesses(report: &super::Report) -> Vec<(bool, &'static str)> {
    use super::hosts::{COLOR_ADVANCED, WAVE_DONE, WAVE_RESTARTS};
    let log = &report.waves;
    let mut witnesses = handoff_witnesses(report);
    let Some(transfer) = log.transfers.first() else {
        return witnesses;
    };
    let restarts: Vec<&(u64, u16, u64, u32)> = (log.admitted.iter())
        .filter(|&&(round, ..)| round > transfer.round)
        .collect();
    let restarted = |&&(_, zone, host, shard): &&(u64, u16, u64, u32)| {
        (log.restarted.iter()).any(|&(of, by, at, _)| (of, by, at) == (zone, host, shard))
    };
    let last_color = COLORS[COLORS.len() - 1].0;
    let advanced = (log.colors.iter()).any(|&(.., color)| color == last_color);
    let done = (log.states.last()).is_some_and(|(_, _, state, _)| *state == State::Done);
    witnesses.extend([
        (
            !restarts.is_empty() && restarts.iter().all(restarted),
            WAVE_RESTARTS,
        ),
        (advanced, COLOR_ADVANCED),
        (done, WAVE_DONE),
    ]);
    witnesses
}

/// The planned handoff's witnesses: the gate admitted the transfer, the sink handed it to the outgoing owner's
/// tenure and that tenure's duties stopped on it; the target's wait read its role, its restart took the lineage arm
/// and its load served every object its sweep asked for; the outgoing host's other shards took neighbour GETs; and
/// the zone's gate read `Idle` after the admission, which it does once the target serves with an enrolled standby.
pub(crate) fn handoff_witnesses(report: &super::Report) -> Vec<(bool, &'static str)> {
    use super::hosts::{
        HANDOFF_ADMITTED, HANDOFF_NEIGHBOUR_GETS, HANDOFF_TARGET_SERVED, HANDOFF_VERIFIED,
    };
    let log = &report.waves;
    let Some(transfer) = (log.transfers.iter())
        .find(|transfer| transfer.handed.is_some() && transfer.stopped.is_some())
    else {
        return vec![(false, HANDOFF_ADMITTED)];
    };
    let (shard, from, to) = (transfer.shard, transfer.from, transfer.to);
    if report.config.scenario.hands_off() == Some(true) {
        return ended_witnesses(report, transfer);
    }
    let changed =
        (report.hosts.role_changes.iter()).any(|&(_, of, host)| of == shard && host == to);
    let arm = (report.volumes.arm.iter()).any(|&(of, host, _)| of == shard && host == to);
    // A report that holds no row of the handed shard, or of a shard its histories name, reads no recovery and no
    // neighbour offer there: the witness that reads it is unreached.
    let row_of = |shard: u32| super::hosts::row_of(report, shard);
    let last = row_of(shard).and_then(|row| row.recoveries.last());
    let full = last.is_some_and(|last| {
        last.host.get() == to
            && last
                .sweep
                .is_some_and(|(of, served)| of > 0 && of == served)
    });
    let neighbours = (report.evidence.histories.iter()).any(|(of, versions)| {
        let owned = versions
            .first()
            .is_some_and(|first| first.owner.get() == from);
        owned && of.get() != shard && row_of(of.get()).is_some_and(|row| row.neighbour.offered > 0)
    });
    let verified = (log.states.iter())
        .any(|&(round, _, state, _)| round > transfer.round && state == State::Idle);
    vec![
        (true, HANDOFF_ADMITTED),
        (changed && arm && full, HANDOFF_TARGET_SERVED),
        (neighbours, HANDOFF_NEIGHBOUR_GETS),
        (verified, HANDOFF_VERIFIED),
    ]
}

/// The handed shard's recovery after `transfer`: its last recovery, when that one stands at a tenure above the tenure
/// that the request the sink handed to the outgoing owner binds. The boot tenure's recovery, and any recovery that
/// came before the request was handed, stand at or below that tenure, whichever host ran them, and a report whose
/// sink handed the outgoing owner no request it took has none, as a report that holds no row of the shard has none.
fn recovered_after<'r>(
    report: &'r super::Report,
    transfer: &Transfer,
) -> Option<&'r super::Recovered> {
    let handed = (report.waves.handed.iter()).find(|handed| {
        handed.taken && (handed.host, handed.shard) == (transfer.from, transfer.shard)
    })?;
    let recoveries = &super::hosts::row_of(report, transfer.shard)?.recoveries;
    (recoveries.last()).filter(|recovery| recovery.tenure > handed.tenure)
}

/// The ended form's witnesses after the transfer: the target's restart refused `Local(Ended)` with no device
/// command and parked until a view period of its park read its role again, the loop designated a host other than
/// the target for the shard's fresh need, and that host took the shard over behind the mark of the target and served every
/// object its sweep asked for. The load read is the shard's recovery after the transfer ([`recovered_after`]): the
/// boot tenure's recovery is on the outgoing host, which the loop may designate. A command inside a view period of
/// the park fails `hosts::PARKED_PERIOD` ahead of these witnesses. They reuse the scripted ended handoff's witness
/// names.
fn ended_witnesses(report: &super::Report, transfer: &Transfer) -> Vec<(bool, &'static str)> {
    use super::hosts::{DESIGNATED_RECOVERED, FRESH_DESIGNATED, HANDOFF_ADMITTED, TARGET_PARKED};
    use crate::failover::standbys::Need;
    let (shard, to) = (transfer.shard, transfer.to);
    let log = &report.hosts;
    let parked = log.parks.iter().any(|park| {
        park.shard == shard
            && park.host == to
            && park.exit
                == crate::host::Exit::Refused(crate::host::Refusal::Restart(
                    crate::failover::restart::Check::Local(crate::failover::restart::Local::Ended),
                ))
            && park.commands.is_empty()
            && (park.left.as_ref()).is_some_and(|(_, exit)| {
                matches!(
                    exit,
                    Some(crate::host::Exit::Rerun(
                        crate::host::Rerun::RoleChanged | crate::host::Rerun::RoleUnsettled
                    ))
                )
            })
    });
    let fresh = super::reconcile::Repair::Need(Need::Fresh);
    let designated: Vec<u64> = (report.recon.designations.iter())
        .filter(|d| d.shard == shard && d.host != to && d.repair == fresh)
        .map(|d| d.host)
        .collect();
    let last = recovered_after(report, transfer);
    let recovered = designated.iter().any(|&host| {
        let taken = (log.takeovers.iter()).any(|attempt| {
            attempt.shard == shard && attempt.host == host && attempt.refused.is_none()
        });
        let full = last.is_some_and(|last| {
            last.host.get() == host
                && last
                    .sweep
                    .is_some_and(|(of, served)| of > 0 && of == served)
        });
        taken && full
    });
    vec![
        (true, HANDOFF_ADMITTED),
        (parked, TARGET_PARKED),
        (!designated.is_empty(), FRESH_DESIGNATED),
        (
            super::hosts::marked(report, shard, to) && recovered,
            DESIGNATED_RECOVERED,
        ),
    ]
}

/// A restart request of `shard` at generation 1 and attempt count 1, owned by host `to` and sealed under its key.
fn sealed(to: Host, shard: Shard) -> [u8; crate::failover::planned::REQUEST_LEN] {
    use crate::failover::planned::{Kind, PlannedRequest, Sequence, encode};
    let request = PlannedRequest {
        kind: Kind::Restart,
        operation: crate::failover::report::ExitOperation::new([7; 16]).unwrap(),
        sequence: Sequence::of(1, 1),
        shard,
        generation: crate::net::ownership::ShardGeneration::new(1).unwrap(),
        attempts: 1,
        owner: to,
        deadline_us: NonZeroU32::new(DEADLINE_US).unwrap(),
    };
    encode(&request, &RequestKey::derive(&super::hosts::host_key(to)))
}

/// ONE-ROUTE: the sink hands a request to the tenure that serves its shard on the host it is addressed to, and
/// answers an unknown delivery, with nothing handed, for a request addressed to another host, for a shard the
/// addressed host does not serve, and for bytes that do not decode under the addressed host's key.
#[test]
fn the_sink_hands_a_request_only_to_the_tenure_that_serves_its_shard_on_the_addressed_host() {
    use crate::failover::sim::host;
    let (shard, other) = (Shard::new(1).unwrap(), Shard::new(2).unwrap());
    let (serving, beside) = (host(1001), host(1002));
    let link: &'static Link = Box::leak(Box::default());
    let mut sink = Sink {
        links: Rc::new(RefCell::new(BTreeMap::from([(0, link)]))),
        cells: vec![(shard, serving), (other, beside)],
        round: 7,
        log: Rc::default(),
        dropped: false,
        withheld: false,
        stale: false,
        short: None,
    };
    let delivered = |link: &Link| {
        let mut count = 0;
        link.inbox.drain(|_| count += 1);
        count
    };
    assert_eq!(
        sink.deliver(beside, &sealed(beside, shard)),
        Delivery::Unknown
    );
    assert_eq!(
        sink.deliver(serving, &sealed(serving, other)),
        Delivery::Unknown
    );
    assert_eq!(
        sink.deliver(beside, &sealed(serving, shard)),
        Delivery::Unknown
    );
    assert_eq!(delivered(link), 0);
    assert_eq!(
        sink.deliver(serving, &sealed(serving, shard)),
        Delivery::Delivered
    );
    assert_eq!(delivered(link), 1);
    let handed: Vec<(u64, u32, bool)> = (sink.log.borrow().handed.iter())
        .map(|handed| (handed.host, handed.shard, handed.taken))
        .collect();
    assert_eq!(
        handed,
        [(1002, 1, false), (1001, 2, false), (1001, 1, true)],
        "a request that does not decode is not logged"
    );
}

/// In the retried case the sink reseals the first request of a deploy phase with a deadline of one microsecond under
/// the addressed host's key when it is for the shard the sink names, every other field kept. It hands the phase's
/// second request for that shard, and the first request of a phase for another shard, as each was sealed.
#[test]
fn the_sink_shortens_the_deadline_of_a_phase_s_first_request_for_the_shard_it_names() {
    use crate::failover::planned::{Kind, PlannedRequest, Sequence, decode, encode};
    use crate::failover::sim::host;
    let (short, other) = (Shard::new(1).unwrap(), Shard::new(2).unwrap());
    let (first, second) = (host(1001), host(1002));
    let links: [&'static Link; 2] = [Box::leak(Box::default()), Box::leak(Box::default())];
    let mut sink = Sink {
        links: Rc::new(RefCell::new(BTreeMap::from([(0, links[0]), (1, links[1])]))),
        cells: vec![(short, first), (other, second)],
        round: 7,
        log: Rc::default(),
        dropped: false,
        withheld: false,
        stale: false,
        short: Some(short),
    };
    let mut handed = Vec::new();
    for (at, shard, to, counter) in [
        (0, short, first, 1),
        (0, short, first, 2),
        (1, other, second, 1),
    ] {
        let sealed = PlannedRequest {
            kind: Kind::Restart,
            operation: crate::failover::report::ExitOperation::new([7; 16]).unwrap(),
            sequence: Sequence::of(STARTED_S, counter),
            shard,
            generation: crate::net::ownership::ShardGeneration::new(1).unwrap(),
            attempts: 1,
            owner: to,
            deadline_us: NonZeroU32::new(DEADLINE_US).unwrap(),
        };
        let key = RequestKey::derive(&super::hosts::host_key(to));
        assert_eq!(
            sink.deliver(to, &encode(&sealed, &key)),
            Delivery::Delivered
        );
        let mut taken = Vec::new();
        links[at].inbox.drain(|inbound| taken.push(inbound));
        let [Inbound::Request(request)] = taken[..] else {
            panic!("one request for shard {shard:?}: {taken:?}");
        };
        let decoded = decode(request.as_bytes(), to, &key).expect("a request under the host's key");
        handed.push((sealed, *decoded.request()));
    }
    let (sealed, shortened) = handed[0];
    let expected = PlannedRequest {
        deadline_us: NonZeroU32::MIN,
        ..sealed
    };
    assert_eq!(shortened, expected);
    assert_eq!(handed[1].1, handed[1].0, "the phase's second request");
    assert_eq!(handed[2].1, handed[2].0, "another shard's request");
}

/// Under `Plant::RequestDropped` the sink answers `Delivered` for a request that decodes under the addressed host's
/// key, hands and logs nothing, and notes that it withheld one. Bytes that do not decode under that key get the
/// unplanted sink's answer, and the sink notes nothing for them.
#[test]
fn a_dropping_sink_notes_the_requests_it_withholds_and_no_undecoded_bytes() {
    use crate::failover::sim::host;
    let shard = Shard::new(1).unwrap();
    let (serving, beside) = (host(1001), host(1002));
    let link: &'static Link = Box::leak(Box::default());
    let mut sink = Sink {
        links: Rc::new(RefCell::new(BTreeMap::from([(0, link)]))),
        cells: vec![(shard, serving)],
        round: 7,
        log: Rc::default(),
        dropped: true,
        withheld: false,
        stale: false,
        short: None,
    };
    assert_eq!(
        sink.deliver(beside, &sealed(serving, shard)),
        Delivery::Unknown
    );
    assert!(!sink.withheld, "the bytes decode under no key of H1002");
    assert_eq!(
        sink.deliver(serving, &sealed(serving, shard)),
        Delivery::Delivered
    );
    assert!(sink.withheld);
    let mut handed = 0;
    link.inbox.drain(|_| handed += 1);
    assert_eq!((handed, sink.log.borrow().handed.len()), (0, 0));
}

/// The reason a cell stopped before the withdrawal resumes its tenure for; `None` for every other cell.
pub(crate) fn resume_of(
    fault: super::handoff_faults::HandoffFault,
) -> Option<crate::failover::report::Resume> {
    use super::handoff_faults::HandoffFault;
    use crate::failover::report::Resume;
    match fault {
        HandoffFault::Deadline => Some(Resume::Deadline),
        HandoffFault::Unpublished | HandoffFault::StoreDown => Some(Resume::Store),
        HandoffFault::StandbyChanged => Some(Resume::Standby),
        _ => None,
    }
}

/// The fault cell's witnesses: its fault met the step it names with the answer and the store-down rounds the cell
/// states, or armed its injection, and the run took the path the cell's outcome follows. A host served the shard
/// after the fault when the shard's recovery after the transfer ([`recovered_after`]) is that host's with a full
/// sweep: the outgoing host holds the boot tenure's recovery whether or not anything recovered after the fault.
pub(crate) fn fault_witnesses(
    report: &super::Report,
    fault: super::handoff_faults::HandoffFault,
) -> Vec<(bool, &'static str)> {
    use super::handoff_faults::{Boundary, HandoffFault};
    use super::hosts::{
        DESIGNATED_RECOVERED, FAULT_MET, FRESH_DESIGNATED, HANDOFF_RESUMED, HANDOFF_TARGET_SERVED,
        OUTGOING_CRASHED, OUTGOING_LOST, REQUEST_REFUSED, RESTART_AFTER_WITHDRAWAL,
        TAKEOVER_UNREAD, TARGET_DIED,
    };
    use crate::failover::report::ExitStatus;
    let log = &report.waves;
    let Some(transfer) = log
        .transfers
        .iter()
        .find(|transfer| transfer.handed.is_some())
    else {
        return vec![(false, FAULT_MET)];
    };
    let (shard, from, to) = (transfer.shard, transfer.from, transfer.to);
    let statuses = || {
        (log.exits.iter())
            .filter(|(_, of, _)| *of == shard)
            .map(|(.., s)| *s)
    };
    // A store fault met its step when the duty store gave the cell's answer to the one write at that step and was
    // down for the cell's rounds; every other fault when its injection armed.
    let met = match fault.answer() {
        Some(answer) => log.answered == [answer] && log.down_rounds == fault.down_rounds(),
        None => log.armed,
    };
    let last = recovered_after(report, transfer);
    let served_by = |host: u64| {
        last.is_some_and(|last| {
            last.host.get() == host
                && last
                    .sweep
                    .is_some_and(|(of, served)| of > 0 && of == served)
        })
    };
    let mut witnesses = vec![(met, FAULT_MET)];
    match fault {
        HandoffFault::Refused => {
            // The refusal witness requires the request and its resent copy, a `Stale` binding in the tenure's ledger
            // for each.
            let stale = crate::failover::planned::Binding::Stale;
            let refused = log.bound.len() > 1 && log.bound.iter().all(|bound| *bound == stale);
            witnesses.push((refused && statuses().next().is_none(), REQUEST_REFUSED));
        }
        HandoffFault::Deadline
        | HandoffFault::Unpublished
        | HandoffFault::StandbyChanged
        | HandoffFault::StoreDown => {
            let resumed = resume_of(fault)
                .is_some_and(|reason| statuses().any(|s| s == ExitStatus::Resumed(reason)));
            witnesses.push((resumed, HANDOFF_RESUMED));
        }
        HandoffFault::TransferRefused | HandoffFault::TransferLost => {
            let restarted = (report.duties.exits.iter()).any(|(of, _, exit, _)| {
                *of == shard && *exit == crate::host::Exit::Rerun(crate::host::Rerun::Planned)
            });
            witnesses.push((restarted && served_by(from), RESTART_AFTER_WITHDRAWAL));
        }
        HandoffFault::UnreadTakeover => {
            // The crash fires once the tenure of the outgoing owner's restart in place serves
            // (`handoff_faults::restarted_serves`). The target then took the shard over, the loop read the owner's
            // exit withdrawn, and its two first reads of the record name the outgoing host and then the target two
            // attempts higher: no tick read the tenure of the restart between them.
            witnesses.push((report.crashes > 0, OUTGOING_LOST));
            let taken = (report.hosts.takeovers.iter()).any(|attempt| {
                attempt.shard == shard && attempt.host == to && attempt.refused.is_none()
            });
            let withdrawn = statuses().any(|status| status == ExitStatus::Withdrawn);
            let mut owners = (log.owners.iter())
                .filter(|(_, of, ..)| *of == shard)
                .map(|&(_, _, owner, attempts)| (owner, attempts));
            let unread = (owners.next().zip(owners.next())).is_some_and(|(admitted, next)| {
                admitted.0 == from && next == (to, admitted.1.saturating_add(2))
            });
            witnesses.push((withdrawn && taken && unread, TAKEOVER_UNREAD));
        }
        HandoffFault::TransferUnknown | HandoffFault::Crash(Boundary::TransferSent) => {
            if fault != HandoffFault::TransferUnknown {
                witnesses.push((log.crashed, OUTGOING_CRASHED));
            }
            witnesses.push((served_by(to), HANDOFF_TARGET_SERVED));
        }
        HandoffFault::Crash(_) => {
            witnesses.push((log.crashed, OUTGOING_CRASHED));
            witnesses.push((served_by(from), RESTART_AFTER_WITHDRAWAL));
        }
        HandoffFault::TargetDies => {
            let died = report.crashes > 0;
            witnesses.push((died, TARGET_DIED));
            let fresh = super::reconcile::Repair::Need(crate::failover::standbys::Need::Fresh);
            let designated: Vec<u64> = (report.recon.designations.iter())
                .filter(|d| d.shard == shard && d.host != to && d.repair == fresh)
                .map(|d| d.host)
                .collect();
            witnesses.push((!designated.is_empty(), FRESH_DESIGNATED));
            let recovered = designated.iter().any(|&host| {
                let taken = (report.hosts.takeovers.iter()).any(|attempt| {
                    attempt.shard == shard && attempt.host == host && attempt.refused.is_none()
                });
                taken && served_by(host)
            });
            witnesses.push((recovered, DESIGNATED_RECOVERED));
        }
    }
    witnesses
}
