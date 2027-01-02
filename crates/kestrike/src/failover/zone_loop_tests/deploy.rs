use std::cell::Cell;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    TimeoutFreesSlot,
    /// The gate's view reads no warm-up input from a zone host with no accepted report.
    UnreportedUnread,
    /// The gate's view keeps each host the directory has retired.
    RetiredKept,
}

thread_local! {
    static PLANTED: Cell<Option<Plant>> = const { Cell::new(None) };
}

pub(crate) fn planted(plant: Plant) -> bool {
    PLANTED.with(Cell::get) == Some(plant)
}

/// Whether a plant of the deploy phase is set on the calling thread, whichever [`Plant`] it is.
pub(crate) fn armed() -> bool {
    PLANTED.with(Cell::get).is_some()
}

pub(crate) fn with_plant<T>(plant: Plant, f: impl FnOnce() -> T) -> T {
    PLANTED.with(|cell| cell.set(Some(plant)));
    let out = f();
    PLANTED.with(|cell| cell.set(None));
    out
}

thread_local! {
    static STEPS: Cell<u32> = const { Cell::new(0) };
}

/// Counts one run of the deploy phase's step that names owner's holds behind the view's pass.
pub(crate) fn stepped() {
    STEPS.with(|cell| cell.set(cell.get() + 1));
}

/// The runs of that step `f` makes on this thread.
fn steps_of<T>(f: impl FnOnce() -> T) -> (T, u32) {
    STEPS.with(|cell| cell.set(0));
    let out = f();
    (out, STEPS.with(Cell::get))
}

use std::num::NonZeroU32;

use crate::failover::planned::{Kind, RequestKey, Sequence, decode};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{ShardRecord, VolumeRecord, VolumeState};
use crate::failover::report::tests::bare;
use crate::failover::report::{
    Exit, ExitOperation, ExitStatus, HostReport, Phase, RecordedRole, Recovery, RecoveryKind,
    RecoveryOutcome, Restart, Resume, VolumeEntry, Withdrawal,
};
use crate::failover::retire::Stale;
use crate::failover::rollout::tests::{
    self as gate_tests, at, mint, reads_above, resumption, with_row, writes_above,
};
use crate::failover::rollout::{
    Bounds, Command, Decision, Detail, Family, FormatSet, MoveId, Reason, State, Versions,
    cancel_identity,
};
use crate::failover::serving::State as Serving;
use crate::failover::sim::host;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::deploy::{CommandRefusal, OpenRefusal, Predecessor};
use crate::failover::zone_loop::directory::{Color, DirectoryState, Listing};
use crate::failover::zone_loop::evidence::InstanceState;
use crate::failover::zone_loop::plan::{Moves, Step, Survey};
use crate::failover::zone_loop::sources::Delivery;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::sim::MemLog;
use crate::storage::store::{Client, Key, Store, WatermarkLog};

use super::actuate::{Cell as Actuated, Stalled};
use super::directory::{host_key, instance};
use super::observe::{Fixture, S, START, ZONE, entry, error, in_use, volume};
use super::replace::{receipt, warning};
use super::survey::{designate_all, roomy_fixture, state_of, warm};
use super::takeover_fence::{FRESH_US, nominating};

pub(crate) const SLOT: &str = "an action left flight with no verified evidence and no abandonment";

const OWNER: u64 = 2;
const TARGET: u64 = 3;
const BYSTANDER: u64 = 4;

fn gate_pair(survey: &Survey) -> Option<(State, Option<Reason>)> {
    let gate = survey.status().gate.as_ref()?;
    Some((gate.state, gate.reason))
}

/// On one tick, a copy of the phase's gate gives one answer to `survey` under a view whose pass reads the owner's
/// hold of every shard and under a view that names it for the shards of the gate's watchable actions alone
/// (`ZoneLoop::gate_answers`). The tick helpers of this module and of `actuate` assert it before each actuation, so
/// every tick of every history they drive holds it.
pub(super) fn one_gate_answer<S: Store, L: WatermarkLog>(
    zone: &ZoneLoop<S, L>,
    survey: &Survey,
    now_us: u64,
) {
    if let Some([every, watchable]) = zone.gate_answers(survey, now_us) {
        assert_eq!(
            every, watchable,
            "the gate under the owner's hold of every shard, and of its watchable shards alone"
        );
    }
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    /// `open_deploy` on a loop that takes `Controller::Serves` at this call. The history ahead of the call is that
    /// of a loop under `Controller::Absent`, which read the known empty set of moves, so a case whose subject is the
    /// open phase keeps the enrollments its setup made.
    pub(crate) fn open_served(
        &mut self,
        gate: &StandbyGate,
        bounds: Bounds,
        deadline_us: NonZeroU32,
        started_s: u32,
    ) -> Result<(), OpenRefusal> {
        self.bounds = self.bounds.clone().served();
        self.open_deploy(gate, bounds, deadline_us, started_s, Predecessor::Read)
    }

    pub(crate) fn phased(&mut self, command: Command) -> Result<(), CommandRefusal> {
        let phase = self.deploy.as_ref().map(|deploy| deploy.started_s());
        let command = match (phase, command.order()) {
            (Some(started_s), Some(order)) => at(order.under(started_s), command),
            _ => command,
        };
        self.command(command)
    }
}

struct Zone {
    fixture: Fixture,
    now_us: u64,
    silent: Vec<u64>,
    exit: Option<ExitOperation>,
    /// The status the owner's entry reports for `exit`.
    exit_status: ExitStatus,
    unlisted: bool,
    /// An entry host `BYSTANDER`, neither the shard's owner nor its standby, reports.
    bystander: Option<VolumeEntry>,
    /// An entry of another shard the owner's host reports after its entry of the record's shard.
    sibling: Option<VolumeEntry>,
    serving: Serving,
    /// The attempt of the owner's tenure that the standby's entry nominates for the takeover fence, and the age of its
    /// refusal.
    nominates: Option<(u32, Option<u64>)>,
}

fn deadline() -> NonZeroU32 {
    NonZeroU32::new(20_000_000).unwrap()
}

fn gate_bounds() -> Bounds {
    Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap()
}

impl Zone {
    fn new() -> Self {
        Self::built(true, |_| {})
    }

    /// A zone whose shard names host `TARGET` standby with a live attach, its pair enrolled when `enrolled`, over
    /// the directory listing `listed` edits.
    fn built(enrolled: bool, listed: impl FnOnce(&mut Listing)) -> Self {
        let mut fixture = roomy_fixture(4, 1);
        let listing = fixture.listing.as_mut().unwrap();
        for entry in &mut listing.hosts {
            entry.placement.color = Color(u16::from(entry.host.get() % 2 == 1));
        }
        listed(listing);
        warm(&mut fixture, 12);
        match enrolled {
            true => designate_all(&mut fixture),
            false => super::survey::designate_all_unenrolled(&fixture),
        }
        let mut zone = Self {
            fixture,
            now_us: START + 200 * S,
            silent: Vec::new(),
            exit: None,
            exit_status: ExitStatus::Received,
            unlisted: false,
            bystander: None,
            sibling: None,
            serving: Serving::Serving,
            nominates: None,
        };
        for _ in 0..3 {
            zone.step();
        }
        zone
    }

    fn record(&self) -> ShardRecord {
        let mut client = Client::open(self.fixture.store.clone(), MemLog::default()).unwrap();
        *client
            .read::<ShardRecord>(Key::Shard(record_shard()))
            .unwrap()
            .value()
    }

    fn open(&mut self, started_s: u32) {
        let gate = StandbyGate::qualified();
        let opened = (self.fixture.zone).open_served(&gate, gate_bounds(), deadline(), started_s);
        assert_eq!(opened, Ok(()));
    }

    fn handoff(&self, id: u8) -> Command {
        let record = self.record();
        Command::Handoff {
            id: ExitOperation::new([id; 16]).unwrap(),
            shard: record.shard,
            generation: record.generation,
            attempts: record.attempts,
        }
    }

    fn owner_entry(&self) -> VolumeEntry {
        let record = self.record();
        let name = volume(1);
        VolumeEntry {
            serving: Some(self.serving),
            served: Some(5),
            read_defects: Some(0),
            metadata: Some(crate::failover::report::Metadata::Open),
            retention: crate::failover::rollout::tests::kept(),
            recovery: Recovery {
                kind: Some(crate::failover::report::RecoveryKind::Restart),
                outcome: Some(RecoveryOutcome::Completed),
                ..Recovery::UNAVAILABLE
            },
            exit: self.exit.map(|operation| Exit {
                operation,
                status: self.exit_status,
            }),
            ..entry(name.as_str(), 1, record.generation.get(), record.attempts)
        }
    }

    fn standby_entry(&self) -> VolumeEntry {
        let record = self.record();
        if let Some((attempts, age_us)) = self.nominates {
            return nominating(&ShardRecord { attempts, ..record }, age_us);
        }
        VolumeEntry {
            shard: record.shard,
            named: Some(true),
            phase: Some(Phase::Standby),
            ..bare(volume(1).as_str(), RecordedRole::Standby)
        }
    }

    fn step(&mut self) -> Survey {
        self.publish();
        self.surveyed()
    }

    /// Publishes a report of every host that is not silent.
    fn publish(&mut self) {
        let owner: Vec<VolumeEntry> = std::iter::once(self.owner_entry())
            .chain(self.sibling)
            .collect();
        let standby = self.standby_entry();
        let named = self.record().standby.map(|host| host.get());
        self.fixture.waiting = !self.unlisted;
        for number in 1..=self.fixture.hosts {
            if self.silent.contains(&number) {
                continue;
            }
            let entries: &[VolumeEntry] = match number {
                OWNER => &owner,
                _ if Some(number) == named && !self.unlisted => core::slice::from_ref(&standby),
                BYSTANDER => self.bystander.as_slice(),
                _ => &[],
            };
            self.fixture.publish(number, entries);
        }
    }

    fn publish_only(&mut self, only: u64) {
        let others = (1..=self.fixture.hosts).filter(|&number| number != only);
        let silent = std::mem::replace(&mut self.silent, others.collect());
        self.publish();
        self.silent = silent;
    }

    /// Surveys and actuates one tick over the reports the hosts last published.
    fn surveyed(&mut self) -> Survey {
        let survey = self.survey();
        self.actuated(survey)
    }

    /// Surveys one tick over the reports the hosts last published and runs no actuate, so the caller reads the
    /// loop between the two.
    fn survey(&mut self) -> Survey {
        let directory = Ok(self.fixture.directory());
        (self.fixture.zone).survey(directory, &mut self.fixture.world, self.now_us)
    }

    fn actuated(&mut self, survey: Survey) -> Survey {
        let gate = StandbyGate::qualified();
        one_gate_answer(&self.fixture.zone, &survey, self.now_us);
        let world = &mut self.fixture.world;
        (self.fixture.zone)
            .actuate(&gate, &survey, self.now_us, world)
            .unwrap();
        self.now_us += 10 * S;
        survey
    }

    fn rebuild(&mut self, log: Vec<crate::failover::rollout::Action>) {
        let rebuilt = self
            .fixture
            .zone
            .rebuild_deploy(log, Vec::new(), None, self.now_us);
        assert_eq!(rebuilt, Some(Ok(())));
    }

    /// Rebuilds the open phase's gate from an empty action log and the controller's standing `moves`.
    fn restore(&mut self, moves: Vec<(crate::failover::records::Host, MoveId)>) {
        let rebuilt = (self.fixture.zone).rebuild_deploy(Vec::new(), moves, None, self.now_us);
        assert_eq!(rebuilt, Some(Ok(())));
    }

    fn unreleased(&self) -> usize {
        let deploy = self.fixture.zone.deploy.as_ref().unwrap();
        deploy.gate().unreleased().count()
    }

    fn requests(&self) -> Vec<crate::failover::planned::PlannedRequest> {
        decoded(&self.fixture)
    }
}

fn decoded(fixture: &Fixture) -> Vec<crate::failover::planned::PlannedRequest> {
    let key = |number: u64| RequestKey::derive(&host_key(number));
    (fixture.world.requests.iter())
        .map(|(to, bytes)| *decode(bytes, *to, &key(to.get())).unwrap().request())
        .collect()
}

fn operations_sent(fixture: &Fixture) -> Vec<ExitOperation> {
    (decoded(fixture).iter())
        .map(|request| request.operation)
        .collect()
}

/// Enrolls a pair for each shard's named standby in its active volume's record.
pub(super) fn enroll_standbys(fixture: &mut Fixture) {
    let mut client = Client::open(fixture.store.clone(), MemLog::default()).unwrap();
    for number in 1..=fixture.shards {
        let shard = crate::net::ownership::Shard::new(number).unwrap();
        let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
        let (active, standby) = (read.value().active, read.value().standby.unwrap());
        let held = client.read::<VolumeRecord>(Key::Volume(active)).unwrap();
        let pair = super::survey::standby_pair(held.value(), standby);
        let bounds = fixture.zone.bounds.bounds();
        let enrolled = held.value().enroll(standby, pair, bounds).unwrap().unwrap();
        client.replace(&held, enrolled).unwrap();
        fixture.world.attach(active, instance(standby.get()));
    }
}

fn record_shard() -> crate::net::ownership::Shard {
    crate::net::ownership::Shard::new(1).unwrap()
}

#[test]
fn an_admitted_transfer_sends_one_request_to_the_owner_bound_to_its_record_and_none_to_the_target()
{
    let mut zone = Zone::new();
    let record = zone.record();
    assert_eq!(
        (record.owner, record.standby),
        (host(OWNER), Some(host(TARGET)))
    );
    zone.open(100);
    zone.rebuild(Vec::new());
    let before = zone.fixture.commits();
    let command = zone.handoff(7);
    zone.fixture.zone.phased(command).unwrap();
    zone.step();
    let admitted = zone.fixture.zone.deployed().unwrap().decisions.clone();
    assert!(
        matches!(admitted[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    zone.step();
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    let mut states = Vec::new();
    for _ in 0..4 {
        let survey = zone.step();
        states.push(gate_pair(&survey).map(|(state, _)| state));
    }
    assert_eq!(
        zone.fixture.commits(),
        before,
        "the deploy phase writes nothing"
    );
    let targets: Vec<u64> = (zone.fixture.world.requests.iter())
        .map(|(to, _)| to.get())
        .collect();
    assert_eq!(targets, [OWNER]);
    let request = zone.requests()[0];
    assert_eq!(
        request.kind,
        Kind::Transfer {
            target: host(TARGET)
        }
    );
    assert_eq!(
        (
            request.shard,
            request.generation,
            request.attempts,
            request.owner
        ),
        (
            record.shard,
            record.generation,
            record.attempts,
            host(OWNER)
        )
    );
    assert_eq!(request.sequence, Sequence::of(100, 1));
    assert!(
        states.iter().all(|state| state == &Some(State::Verifying)),
        "{states:?}"
    );
    assert!(
        decode(
            &zone.fixture.world.requests[0].1,
            host(TARGET),
            &RequestKey::derive(&host_key(TARGET))
        )
        .is_err()
    );
}

#[test]
fn a_deploy_phase_whose_clock_reads_a_tick_past_its_survey_delivers_nothing_and_keeps_its_action() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let command = zone.handoff(7);
    zone.fixture.zone.phased(command).unwrap();
    let gate = StandbyGate::qualified();
    for _ in 0..4 {
        zone.publish();
        let survey = zone.survey();
        one_gate_answer(&zone.fixture.zone, &survey, zone.now_us);
        let clock = Stalled::new(zone.now_us, Some(zone.now_us + 10 * S));
        let world = &mut zone.fixture.world;
        (zone.fixture.zone)
            .actuate(&gate, &survey, clock, world)
            .unwrap();
        zone.now_us += 10 * S;
    }
    assert!(zone.fixture.world.requests.is_empty());
    assert_eq!(zone.unreleased(), 1);
    zone.step();
    assert_eq!(zone.requests().len(), 1);
}

fn unknown_delivery_failures() -> (Vec<&'static str>, Vec<Sequence>) {
    resend_failures(Delivery::Unknown)
}

fn resend_failures(answer: Delivery) -> (Vec<&'static str>, Vec<Sequence>) {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.world.deliveries.extend([answer; 2]);
    let command = zone.handoff(7);
    zone.fixture.zone.phased(command).unwrap();
    let mut failures = Vec::new();
    for round in 0..6 {
        if round == 4 {
            zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
        }
        zone.step();
        if zone.unreleased() != 1 && !failures.contains(&SLOT) {
            failures.push(SLOT);
        }
    }
    let operation = ExitOperation::new([7; 16]).unwrap();
    let (own, others): (Vec<_>, Vec<_>) =
        (zone.requests().into_iter()).partition(|request| request.operation == operation);
    let cancel = cancel_identity(operation);
    assert!(others.iter().all(|request| request.operation == cancel));
    assert_eq!(others.is_empty(), !planted(Plant::TimeoutFreesSlot));
    (
        failures,
        own.iter().map(|request| request.sequence).collect(),
    )
}

#[test]
fn a_delivery_that_times_out_keeps_its_action_and_slot_and_resends_the_same_operation_until_a_report_names_it()
 {
    let (failures, sequences) = unknown_delivery_failures();
    assert_eq!(failures, Vec::<&str>::new());
    assert_eq!(sequences, [Sequence::of(100, 1), Sequence::of(100, 2)]);
}

#[test]
fn a_delivery_the_transport_accepted_is_resent_by_the_rule_of_an_unknown_one() {
    let (failures, sequences) = resend_failures(Delivery::Delivered);
    assert_eq!(failures, Vec::<&str>::new());
    assert_eq!(sequences, [Sequence::of(100, 1), Sequence::of(100, 2)]);
}

#[test]
fn control_timeout_frees_slot_fails_the_unknown_delivery_scenario() {
    let (failures, _) = with_plant(Plant::TimeoutFreesSlot, unknown_delivery_failures);
    assert_eq!(
        failures,
        ["an action left flight with no verified evidence and no abandonment"]
    );
}

#[test]
fn a_replayed_command_sends_one_request_and_a_reopened_phase_sends_above_the_earlier_sequence() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    for _ in 0..2 {
        let command = zone.handoff(7);
        zone.fixture.zone.phased(command).unwrap();
        zone.step();
    }
    assert_eq!(zone.requests().len(), 1);
    let log: Vec<_> = zone
        .fixture
        .zone
        .deploy
        .as_ref()
        .unwrap()
        .gate()
        .unreleased()
        .copied()
        .collect();
    zone.open(200);
    let command = zone.handoff(8);
    zone.fixture.zone.phased(command).unwrap();
    zone.step();
    let waiting = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(waiting.decisions, [Decision::Refused(Reason::Rebuilding)]);
    assert_eq!(zone.requests().len(), 1);
    zone.rebuild(log);
    zone.step();
    let requests = zone.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].operation, requests[0].operation);
    assert_eq!(requests[1].sequence, Sequence::of(200, 1));
    assert!(requests[1].sequence > requests[0].sequence);
}

fn census_steps(survey: &Survey) -> usize {
    (survey.plan().steps.iter())
        .filter(|step| step.shard() == record_shard())
        .filter(|step| {
            matches!(
                step,
                Step::Reserve { .. } | Step::Designate { .. } | Step::Release { .. }
            )
        })
        .count()
}

#[test]
fn an_unreleased_transfer_withholds_the_shard_s_census_steps_until_its_slot_ends() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let command = zone.handoff(7);
    zone.fixture.zone.phased(command).unwrap();
    zone.step();
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    let listed = zone.fixture.world.instances.iter_mut();
    let lost = listed
        .into_iter()
        .find(|listed| listed.instance == instance(TARGET))
        .unwrap();
    lost.state = InstanceState::Terminated;
    zone.silent.push(TARGET);
    let mut withheld = Vec::new();
    for _ in 0..30 {
        withheld.push(census_steps(&zone.step()));
    }
    assert_eq!(withheld.iter().sum::<usize>(), 0, "{withheld:?}");
    let id = ExitOperation::new([7; 16]).unwrap();
    zone.fixture.zone.command(Command::Abandon { id }).unwrap();
    zone.step();
    let mut planned = 0;
    for _ in 0..5 {
        planned += census_steps(&zone.step());
    }
    assert!(
        planned > 0,
        "the lost standby's shard plans its census step once the transfer ends"
    );
}

#[test]
fn a_transfer_whose_target_is_lost_ahead_of_its_first_copy_sends_none_and_leaves_the_shard_s_census_steps_to_the_plan()
 {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let command = zone.handoff(7);
    zone.fixture.zone.phased(command).unwrap();
    zone.step();
    assert_eq!((zone.unreleased(), zone.requests().len()), (1, 0));
    let admitted = zone.record();
    zone.instance_state(TARGET, InstanceState::Terminated);
    zone.silent.push(TARGET);
    let mut planned = Vec::new();
    for _ in 0..70 {
        planned.push(census_steps(&zone.step()));
    }
    assert_eq!(zone.requests().len(), 0, "no copy leaves for a lost target");
    assert_eq!(planned.iter().sum::<usize>(), 1, "{planned:?}");
    let census = super::actuate::census_of(&zone.fixture.store).unwrap();
    let reserved = census.slot(record_shard()).unwrap().host;
    assert!(reserved != host(TARGET) && reserved != admitted.owner);
    let halted = zone.fixture.zone.deployed().unwrap();
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::ProgressUnverified))
    );
    assert_eq!(zone.unreleased(), 1, "the halt keeps the action");
    assert_eq!(zone.record(), admitted, "the owner serves on at its tenure");
    let id = ExitOperation::new([7; 16]).unwrap();
    zone.fixture.zone.command(Command::Abandon { id }).unwrap();
    zone.step();
    assert_eq!(zone.unreleased(), 0);
}

#[test]
fn a_transfer_keeps_its_hold_beside_a_target_proven_silent_with_and_without_an_exit_under_way() {
    for exiting in [false, true] {
        let mut zone = Zone::new();
        zone.open(100);
        zone.rebuild(Vec::new());
        let command = zone.handoff(7);
        zone.fixture.zone.phased(command).unwrap();
        zone.step();
        assert_eq!(zone.unreleased(), 1);
        let admitted = zone.record();
        assert_eq!(admitted.standby, Some(host(TARGET)));
        if exiting {
            zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
        }
        zone.silent.push(TARGET);
        let mut planned = Vec::new();
        let mut named = false;
        for _ in 0..40 {
            let survey = zone.step();
            named |= survey.silent().contains(&record_shard());
            planned.push(census_steps(&survey));
        }
        assert!(named, "{exiting}: the silent set names the shard");
        let census = super::actuate::census_of(&zone.fixture.store);
        let slot = census.and_then(|census| census.slot(record_shard()));
        let slot = slot.map(|slot| slot.host);
        let reserved = planned.iter().sum::<usize>();
        assert_eq!((reserved, slot), (0, None), "{exiting}: {planned:?}");
        assert_eq!(zone.unreleased(), 1);
        assert_eq!(zone.record().owner, admitted.owner);
    }
}

#[test]
fn an_exit_the_owner_reports_ahead_of_the_designation_holds_the_shard_again() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.world.deliveries.push_back(Delivery::Unknown);
    let command = zone.handoff(7);
    zone.fixture.zone.phased(command).unwrap();
    zone.step();
    zone.step();
    assert_eq!((zone.unreleased(), zone.requests().len()), (1, 1));
    zone.instance_state(TARGET, InstanceState::Terminated);
    zone.silent.push(TARGET);
    let mut ticks = 0;
    while census_steps(&zone.survey()) == 0 {
        zone.step();
        ticks += 1;
        assert!(ticks < 30, "the plan takes the shard's census step");
    }
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    let mut withheld = Vec::new();
    for _ in 0..30 {
        withheld.push(census_steps(&zone.step()));
    }
    assert_eq!(withheld.iter().sum::<usize>(), 0, "{withheld:?}");
    assert_eq!(zone.record().standby, Some(host(TARGET)));
    assert_eq!(zone.unreleased(), 1);
}

#[test]
fn a_transfer_whose_target_the_record_no_longer_names_holds_the_shard_only_over_an_exit_in_progress()
 {
    use std::collections::BTreeSet;
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!(zone.unreleased(), 1);
    let shard = zone.record().shard;
    super::survey::designate_attached(&mut zone.fixture, 1, host(BYSTANDER));
    assert_eq!(zone.record().standby, Some(host(BYSTANDER)));
    let survey = zone.step();
    assert_eq!(held_on(&zone, &survey), BTreeSet::new());
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    let survey = zone.step();
    assert_eq!(held_on(&zone, &survey), BTreeSet::from([shard]));
    zone.exit_status = ExitStatus::Resumed(Resume::Standby);
    let survey = zone.step();
    assert_eq!(
        held_on(&zone, &survey),
        BTreeSet::new(),
        "an exit that resumed in place holds nothing"
    );
    assert_eq!((zone.unreleased(), zone.requests().len()), (1, 0));
}

#[test]
fn a_transfer_whose_standby_cannot_serve_it_holds_the_shard_over_each_exit_status_in_progress_and_over_no_ended_one()
 {
    use std::collections::BTreeSet;
    let rows = [
        (ExitStatus::Received, true),
        (ExitStatus::Draining, true),
        (ExitStatus::Withdrawn, true),
        (ExitStatus::Waiting, true),
        (ExitStatus::Restarting(Restart::TransferUnknown), true),
        (ExitStatus::Exited, false),
        (ExitStatus::Resumed(Resume::Standby), false),
    ];
    for (status, holds) in rows {
        let mut zone = Zone::new();
        zone.open(100);
        zone.rebuild(Vec::new());
        zone.fixture.zone.command(zone.handoff(7)).unwrap();
        zone.step();
        let shard = zone.record().shard;
        super::survey::designate_attached(&mut zone.fixture, 1, host(BYSTANDER));
        zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
        zone.exit_status = status;
        let survey = zone.step();
        let held = BTreeSet::from_iter(holds.then_some(shard));
        assert_eq!(held_on(&zone, &survey), held, "{status:?}");
        assert_eq!(zone.unreleased(), 1, "{status:?}");
    }
}

#[test]
fn a_target_that_reads_live_again_behind_another_host_s_reservation_leaves_the_shard_to_the_plan() {
    use std::collections::BTreeSet;
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let shard = zone.record().shard;
    read_lost(&mut zone, TARGET);
    let reserved = |zone: &Zone| {
        let census = super::actuate::census_of(&zone.fixture.store)?;
        Some(census.slot(shard)?.host)
    };
    let mut ticks = 0;
    while reserved(&zone).is_none() {
        zone.step();
        ticks += 1;
        assert!(ticks < 30, "the plan reserves another host");
    }
    assert_ne!(reserved(&zone), Some(host(TARGET)));
    zone.instance_state(TARGET, InstanceState::Running);
    zone.silent.retain(|&number| number != TARGET);
    let live = crate::failover::zone_loop::evidence::HostEvidence::Live;
    let back = (0..12).map(|_| zone.step()).find(|survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        let mut hosts = view.hosts.iter();
        hosts.any(|view| view.entry.host == host(TARGET) && view.verdict == live)
    });
    let back = back.expect("the target reads live again");
    assert_eq!(zone.record().standby, Some(host(TARGET)));
    assert_eq!(held_on(&zone, &back), BTreeSet::new());
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    let survey = zone.step();
    assert_eq!(held_on(&zone, &survey), BTreeSet::from([shard]));
    assert_eq!(zone.unreleased(), 1);
}

fn step_reporting(zone: &mut Zone, owner_entries: &[VolumeEntry]) -> Survey {
    zone.publish();
    zone.fixture.publish(OWNER, owner_entries);
    zone.surveyed()
}

fn attach_requests(zone: &Zone, number: u64) -> usize {
    let sent = super::world::Event::Attach(volume(1), instance(number));
    let events = zone.fixture.world.events();
    events.iter().filter(|event| **event == sent).count()
}

fn bind_live_entries(zone: &Zone) {
    let mut client = Client::open(zone.fixture.store.clone(), MemLog::default()).unwrap();
    let read = client.read::<VolumeRecord>(Key::Volume(volume(1))).unwrap();
    let mut bound = read.value().clone();
    let live: Vec<u32> = bound.live_attaches().map(|(seq, _)| seq).collect();
    for event in &mut bound.events {
        if live.contains(&event.seq) {
            event.instance = Some(instance(event.host.get()));
        }
    }
    client.replace(&read, bound).unwrap();
}

fn attach_record_follows_a_hold_of(hold: usize) {
    use std::collections::BTreeSet;
    let mut zone = Zone::new();
    bind_live_entries(&zone);
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let admitted = zone.record();
    let shard = admitted.shard;
    read_lost(&mut zone, TARGET);
    let reserved = |zone: &Zone| {
        let census = super::actuate::census_of(&zone.fixture.store)?;
        Some(census.slot(shard)?.host)
    };
    let mut ticks = 0;
    while reserved(&zone).is_none() {
        zone.step();
        ticks += 1;
        assert!(ticks < 30, "the plan reserves another host");
    }
    let displacing = reserved(&zone).unwrap();
    assert!(displacing != host(TARGET) && displacing != admitted.owner);
    let active = |zone: &Zone| {
        let mut client = Client::open(zone.fixture.store.clone(), MemLog::default()).unwrap();
        let read = client.read::<VolumeRecord>(Key::Volume(admitted.active));
        read.unwrap().into_value()
    };
    assert!(active(&zone).live(displacing).is_none());
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    zone.exit_status = ExitStatus::Draining;
    let record_step = Step::RecordAttach {
        shard,
        host: displacing,
        target: crate::failover::retire::Target::of(&admitted),
    };
    let enrolling = ShardState::Enrolling {
        need: crate::failover::standbys::Need::Standby,
        phase: crate::failover::zone_loop::status::EnrollPhase::Reserved,
        host: displacing,
    };
    for tick in 0..hold {
        let survey = zone.step();
        assert_eq!(held_on(&zone, &survey), BTreeSet::from([shard]), "{tick}");
        assert_eq!(state_of(survey.plan(), 1).0, enrolling, "tick {tick}");
        assert!(
            !survey.plan().steps.contains(&record_step),
            "tick {tick}: {:?}",
            survey.plan().steps
        );
    }
    zone.instance_state(TARGET, InstanceState::Running);
    zone.silent.retain(|&number| number != TARGET);
    let live = crate::failover::zone_loop::evidence::HostEvidence::Live;
    let back = (0..12).map(|_| zone.step()).find(|survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        let mut hosts = view.hosts.iter();
        hosts.any(|view| view.entry.host == host(TARGET) && view.verdict == live)
    });
    let back = back.expect("the target reads live again");
    assert_eq!(held_on(&zone, &back), BTreeSet::from([shard]));
    assert_eq!(reserved(&zone), Some(displacing));
    zone.fixture.world.detach(volume(1), instance(TARGET));
    let requests = attach_requests(&zone, TARGET);
    let survey = zone.step();
    let request = Step::Attach {
        shard,
        host: host(TARGET),
        target: crate::failover::retire::Target::of(&admitted),
    };
    assert_eq!(held_on(&zone, &survey), BTreeSet::from([shard]));
    assert_eq!(survey.plan().steps, [request]);
    assert_eq!(
        attach_requests(&zone, TARGET),
        requests + 1,
        "the provider takes the target's attach request"
    );
    assert_eq!(zone.record(), admitted);
    zone.exit_status = ExitStatus::Resumed(Resume::Standby);
    let survey = zone.step();
    assert_eq!(held_on(&zone, &survey), BTreeSet::new());
    assert_eq!(
        survey.plan().steps,
        [record_step],
        "the displacing host's attach record follows the hold"
    );
    assert_eq!(reserved(&zone), Some(displacing));
}

#[test]
fn under_a_hold_a_displacing_host_s_attach_record_waits_and_the_omitted_target_takes_its_attach_request()
 {
    attach_record_follows_a_hold_of(8);
}

#[test]
fn a_hold_past_the_attach_bound_leaves_the_displacing_host_its_slot_and_its_attach_record() {
    attach_record_follows_a_hold_of(95);
}

#[test]
fn under_a_hold_past_the_attach_bound_the_omitted_target_keeps_its_attach_request() {
    use std::collections::BTreeSet;
    let mut zone = Zone::new();
    bind_live_entries(&zone);
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let admitted = zone.record();
    let shard = admitted.shard;
    let store = zone.fixture.store.clone();
    let client = Client::open(
        crate::storage::store::sim::AsReconciler(store),
        MemLog::default(),
    );
    let slot = crate::failover::reconcile::Reconciler::new(client.unwrap()).reserve(
        &StandbyGate::qualified(),
        &crate::failover::standbys::Population { cap: 8 },
        zone.fixture.zone.bounds.bounds(),
        ZONE,
        shard,
        crate::storage::store_tests::target_now(&zone.fixture.store, shard),
        &crate::failover::standbys::tests::roomy(host(TARGET)),
        |_| None,
        |_, _, _| false,
    );
    assert_eq!(slot.unwrap().host(), host(TARGET));
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    zone.exit_status = ExitStatus::Draining;
    let refusals = [super::world::AttachFault::Refuse; 512];
    zone.fixture.world.faults.attach.extend(refusals);
    zone.fixture.world.detach(volume(1), instance(TARGET));
    let request = Step::Attach {
        shard,
        host: host(TARGET),
        target: crate::failover::retire::Target::of(&admitted),
    };
    for tick in 0..95 {
        let survey = zone.step();
        assert_eq!(held_on(&zone, &survey), BTreeSet::from([shard]), "{tick}");
        assert_eq!(survey.plan().steps, [request], "tick {tick}");
    }
    assert_eq!(zone.record(), admitted);
}

#[test]
fn a_hold_past_the_attach_bound_behind_the_target_s_detach_leaves_the_displacing_host_its_slot() {
    use std::collections::BTreeSet;
    let mut zone = Zone::new();
    bind_live_entries(&zone);
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let admitted = zone.record();
    let shard = admitted.shard;
    read_lost(&mut zone, TARGET);
    let reserved = |zone: &Zone| {
        let census = super::actuate::census_of(&zone.fixture.store)?;
        Some(census.slot(shard)?.host)
    };
    let mut ticks = 0;
    while reserved(&zone).is_none() {
        zone.step();
        ticks += 1;
        assert!(ticks < 30, "the plan reserves another host");
    }
    let displacing = reserved(&zone).unwrap();
    assert!(displacing != host(TARGET) && displacing != admitted.owner);
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    zone.exit_status = ExitStatus::Draining;
    zone.instance_state(TARGET, InstanceState::Running);
    zone.silent.retain(|&number| number != TARGET);
    let live = crate::failover::zone_loop::evidence::HostEvidence::Live;
    let back = (0..12).map(|_| zone.step()).find(|survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        let mut hosts = view.hosts.iter();
        hosts.any(|view| view.entry.host == host(TARGET) && view.verdict == live)
    });
    back.expect("the target reads live again");
    let refusals = [super::world::AttachFault::Refuse; 512];
    zone.fixture.world.faults.attach.extend(refusals);
    zone.fixture.world.detach(volume(1), instance(TARGET));
    let target = crate::failover::retire::Target::of(&admitted);
    let request = Step::Attach {
        shard,
        host: host(TARGET),
        target,
    };
    for tick in 0..95 {
        let survey = zone.step();
        assert_eq!(held_on(&zone, &survey), BTreeSet::from([shard]), "{tick}");
        assert_eq!(survey.plan().steps, [request], "tick {tick}");
        assert_eq!(reserved(&zone), Some(displacing), "tick {tick}");
    }
    zone.exit_status = ExitStatus::Resumed(Resume::Standby);
    let survey = zone.step();
    assert_eq!(held_on(&zone, &survey), BTreeSet::new());
    let record_step = Step::RecordAttach {
        shard,
        host: displacing,
        target,
    };
    assert_eq!(
        survey.plan().steps,
        [record_step],
        "the displacing host's attach record follows the hold"
    );
    assert_eq!(reserved(&zone), Some(displacing));
}

#[test]
fn a_reserved_host_a_transfer_s_hold_keeps_back_leaves_the_zone_s_one_enrollment_unit_to_another_shard()
 {
    use std::collections::BTreeSet;

    use crate::failover::standbys::Need;
    use crate::failover::zone_loop::plan::{ShardPlan, Unit};
    use crate::failover::zone_loop::status::{EnrollPhase, Limit};
    use crate::net::ownership::Shard;
    let mut zone = Zone::two_shards();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let admitted = zone.record();
    let (held, other) = (admitted.shard, Shard::new(2).unwrap());
    read_lost(&mut zone, 7);
    let slot = |zone: &Zone, shard: Shard| {
        let census = super::actuate::census_of(&zone.fixture.store)?;
        Some(census.slot(shard)?.host)
    };
    let mut ticks = 0;
    while slot(&zone, held).is_none() {
        zone.step();
        ticks += 1;
        assert!(ticks < 30, "the plan reserves another host");
    }
    let displacing = slot(&zone, held).unwrap();
    assert!(displacing != host(7) && displacing != admitted.owner);
    let attached = {
        let mut client = Client::open(zone.fixture.store.clone(), MemLog::default()).unwrap();
        let read = client.read::<VolumeRecord>(Key::Volume(admitted.active));
        read.unwrap().value().live(displacing)
    };
    assert_eq!(attached, None);
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    zone.exit_status = ExitStatus::Draining;
    let record_step = Step::RecordAttach {
        shard: held,
        host: displacing,
        target: crate::failover::retire::Target::of(&admitted),
    };
    let reserved = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host: displacing,
    };
    let row = |survey: &Survey, shard: Shard| -> ShardPlan {
        let mut rows = survey.plan().shards.iter();
        *rows.find(|row| row.shard == shard).unwrap()
    };
    let reads = |survey: &Survey| {
        let row = row(survey, held);
        let records = survey.plan().steps.contains(&record_step);
        (row.state, row.unit, row.limit, records)
    };
    let first = zone.step();
    assert_eq!(held_on(&zone, &first), BTreeSet::from([held]));
    let mut under = vec![reads(&first)];
    zone.instance_state(8, InstanceState::Terminated);
    zone.silent.push(8);
    let starts = |survey: &Survey| {
        let state = row(survey, other).state;
        let phase = EnrollPhase::Unreserved;
        let start = matches!(state, ShardState::Enrolling { phase: at, .. } if at == phase);
        start && !survey.plan().holds.zone_host
    };
    let mut starting = None;
    while starting.is_none() {
        assert!(under.len() < 14, "shard 2 reads its start under the hold");
        let survey = zone.step();
        assert_eq!(held_on(&zone, &survey), BTreeSet::from([held]));
        under.push(reads(&survey));
        starting = Some(survey).filter(|survey| starts(survey));
    }
    let starting = starting.unwrap();
    let rows = (row(&starting, held), row(&starting, other));
    let ShardState::Enrolling { host: taking, .. } = rows.1.state else {
        panic!("{rows:?}");
    };
    let reserve = (other, taking);
    let reserves = |step: &Step| match *step {
        Step::Reserve { shard, host, .. } => (shard, host) == reserve,
        _ => false,
    };
    assert!(
        starting.plan().steps.iter().any(reserves),
        "shard 2's start takes the zone's one unit under the hold of shard 1: {rows:?}"
    );
    assert_eq!(rows.1.limit, None);
    assert_eq!(starting.plan().inflight, 0);
    assert_eq!(starting.plan().taken, [reserve]);
    assert_eq!(starting.status().holders, Some(vec![reserve]));
    assert_eq!(first.plan().inflight, 0);
    assert_eq!(first.status().inflight, Some(0));
    assert_eq!(first.status().holders, Some(Vec::new()));
    assert_eq!(
        under,
        vec![(reserved, Unit::Absent, None, false); under.len()],
        "under the hold the reserved host of shard 1 holds no unit"
    );
    assert_eq!(slot(&zone, held), Some(displacing));
    zone.exit_status = ExitStatus::Resumed(Resume::Standby);
    let behind = zone.step();
    assert_eq!(held_on(&zone, &behind), BTreeSet::new());
    assert_eq!(row(&behind, other).unit, Unit::Held);
    assert_eq!(behind.plan().inflight, 1);
    assert_eq!(behind.status().holders, Some(vec![reserve]));
    let waits = Some(Limit::EnrollInflightMax);
    assert_eq!(
        reads(&behind),
        (reserved, Unit::Waiting, waits, false),
        "behind the hold the reserved host asks, and waits while shard 2 holds the one unit"
    );
    let kept_back = ShardPlan {
        unit: Unit::Absent,
        limit: None,
        ..row(&behind, held)
    };
    assert_eq!(
        rows.0, kept_back,
        "the hold changes the unit of the row alone"
    );
    assert_eq!(slot(&zone, held), Some(displacing));
    super::survey::designate_attached(&mut zone.fixture, 2, taking);
    let freed = zone.step();
    assert_eq!(held_on(&zone, &freed), BTreeSet::new());
    assert_eq!(row(&freed, other).unit, Unit::Absent);
    assert_eq!(
        reads(&freed),
        (reserved, Unit::Held, None, true),
        "the reserved host takes the unit shard 2's enrollment freed, and its attach record"
    );
    assert_eq!(freed.plan().inflight, 1);
    assert_eq!(slot(&zone, held), Some(displacing));
}

#[test]
fn a_transfer_s_copy_waits_while_the_listing_s_row_of_its_volume_cannot_be_read_behind_an_omission()
{
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!((zone.unreleased(), zone.requests().len()), (1, 0));
    let unlanded = [super::world::AttachFault::Unlanded; 64];
    zone.fixture.world.faults.attach.extend(unlanded);
    zone.fixture.world.detach(volume(1), instance(TARGET));
    let omitted = zone.step();
    let requesting = ShardState::Enrolling {
        need: crate::failover::standbys::Need::Standby,
        phase: crate::failover::zone_loop::status::EnrollPhase::Recorded,
        host: host(TARGET),
    };
    assert_eq!(omitted.status().shards[0].state, requesting);
    assert_eq!(zone.requests().len(), 0);
    let rows = zone.fixture.world.volumes.iter_mut();
    let row = rows.into_iter().find(|row| row.volume == volume(1));
    let row = row.expect("the active volume's row");
    row.attachments.clear();
    row.condition.state = crate::failover::zone_loop::evidence::ListedVolumeState::InUse;
    for tick in 0..6 {
        let survey = zone.step();
        let view = survey.observation().zone.as_ref().unwrap();
        assert!(view.volumes.is_ok() && view.listing(volume(1)).is_none());
        assert_eq!(
            survey.status().shards[0].state,
            ShardState::Protected,
            "tick {tick}: a row that reads in use with no attachment omits nothing"
        );
        assert_eq!(zone.requests().len(), 0, "tick {tick}: no copy leaves");
    }
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_ne!(outcome.state, State::Halted);
    assert_eq!(zone.unreleased(), 1);
    let row = zone.fixture.world.volumes.iter_mut();
    let row = row.into_iter().find(|row| row.volume == volume(1)).unwrap();
    row.attachments = [OWNER, TARGET]
        .map(|number| instance(number).as_str().to_owned())
        .into();
    zone.step();
    zone.step();
    assert_eq!(
        zone.requests().len(),
        1,
        "the copy leaves over a row that shows the target"
    );
}

fn transfer_behind_a_renamed_standby() -> (Zone, crate::net::ownership::Shard, ExitOperation) {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!(zone.unreleased(), 1);
    let shard = zone.record().shard;
    super::survey::designate_attached(&mut zone.fixture, 1, host(BYSTANDER));
    assert_eq!(zone.record().standby, Some(host(BYSTANDER)));
    (zone, shard, ExitOperation::new([7; 16]).unwrap())
}

#[test]
fn a_report_that_drops_the_owner_s_entry_behind_a_drain_keeps_the_shard_held_until_the_progress_bound_halts_the_gate()
 {
    use crate::failover::report::alarm_tests::fired_on_parts;
    use std::collections::BTreeSet;
    let (mut zone, shard, id) = transfer_behind_a_renamed_standby();
    let survey = zone.step();
    assert_eq!(held_on(&zone, &survey), BTreeSet::new());
    zone.exit = Some(id);
    zone.exit_status = ExitStatus::Draining;
    let survey = zone.step();
    assert_eq!(held_on(&zone, &survey), BTreeSet::from([shard]));
    let other = VolumeEntry {
        shard: crate::net::ownership::Shard::new(2).unwrap(),
        exit: None,
        ..zone.owner_entry()
    };
    let live = crate::failover::zone_loop::evidence::HostEvidence::Live;
    let mut halted = None;
    for tick in 0..70 {
        let survey = step_reporting(&mut zone, &[other]);
        let view = survey.observation().zone.as_ref().unwrap();
        let owner = (view.hosts.iter()).find(|view| view.entry.host == host(OWNER));
        let owner = owner.unwrap();
        let report = owner.report.as_deref().unwrap();
        assert_eq!(
            (owner.verdict, owner.answered, report.entries.len()),
            (live, true, 1),
            "tick {tick}: the owner reads live under a fresh report that lacks the shard's entry alone"
        );
        assert_eq!(
            held_on(&zone, &survey),
            BTreeSet::from([shard]),
            "tick {tick}: a report with no entry of the shard shows nothing of the exit it reported"
        );
        let outcome = zone.fixture.zone.deployed().unwrap();
        if outcome.state == State::Halted {
            halted = Some((tick, outcome.reason));
            break;
        }
    }
    let (tick, reason) = halted.expect("the progress bound halts the gate");
    assert_eq!(reason, Some(Reason::ProgressUnverified));
    assert!(tick >= 50, "the halt comes at the progress bound: {tick}");
    assert_eq!(zone.record().standby, Some(host(BYSTANDER)));
    let part = zone.sealed();
    assert_eq!(fired_on_parts("wave-halted", &[part]), 1);
    assert_eq!(zone.unreleased(), 1, "the halt keeps the action");
    zone.exit = None;
    let survey = zone.step();
    assert_eq!(
        held_on(&zone, &survey),
        BTreeSet::new(),
        "the owner's entry with no exit of the action ends the hold under the halt"
    );
}

/// The final entry of an incarnation that ended held shows an owner that is held and serves nothing, so it ends no
/// transfer's hold. The scene is the one of the case above: an unreleased transfer whose record names another
/// standby than its target, behind a report that showed the exit draining. Each row's next report holds one entry
/// of the shard, which `held_shape` reads as the row's shape and which stands on the active volume at the admitted
/// tenure and names no exit. The rows are the entries the host's builders give a restart held on a bump whose
/// reply is unknown, on a bump that was not sent, in its lineage arm at a full registrant table and at a failed
/// first Report, and a bring-up held on a load that ended unloadable, collided or metadata-failed. Under each the
/// shard stays held, as it does under a report with no entry of the shard, and the serving owner's entry with no
/// exit then ends the hold.
#[test]
fn the_final_entry_of_a_held_incarnation_at_the_admitted_tenure_keeps_the_transfer_s_shard_held() {
    use super::held::{held, held_unsent};
    use crate::failover::report::{HeldShape, Metadata};
    use crate::failover::restart::{Check, Failed, Lineage};
    use crate::host::agent::tests::{held_load_final, refused_final, unrefused_load_final};
    use std::collections::BTreeSet;
    let run = crate::host::link::tests::run(7);
    let refused = |record: &ShardRecord, check| {
        let entry = refused_final(record, run, check).entry;
        entry.expect("the refusal's final entry")
    };
    let full = |record: &ShardRecord| refused(record, Check::Lineage(Lineage::Full));
    let unreported = |record: &ShardRecord| refused(record, Check::FirstReport(Failed(None)));
    let unloadable = |record: &ShardRecord| {
        let entry = held_load_final(record, run).entry;
        entry.expect("the held load's final entry")
    };
    let unrefused = |record: &ShardRecord, ending| {
        let entry = unrefused_load_final(record, run, ending).entry;
        entry.expect("the held load's final entry")
    };
    let collided = |record: &ShardRecord| unrefused(record, Metadata::Collided);
    let failed = |record: &ShardRecord| unrefused(record, Metadata::MetadataFailed);
    type Build<'a> = &'a dyn Fn(&ShardRecord) -> VolumeEntry;
    let rows: [(&str, HeldShape, Build<'_>); 7] = [
        ("an unknown bump", HeldShape::BumpUnknown, &held),
        ("an unsent bump", HeldShape::BumpUnsent, &held_unsent),
        ("the lineage arm", HeldShape::Lineage, &full),
        ("a failed first Report", HeldShape::Refusal, &unreported),
        ("an unloadable load", HeldShape::Load, &unloadable),
        ("a collided load", HeldShape::Load, &collided),
        ("a metadata-failed load", HeldShape::Load, &failed),
    ];
    let live = crate::failover::zone_loop::evidence::HostEvidence::Live;
    let mut read = Vec::new();
    let mut expected = Vec::new();
    for (name, shape, build) in rows {
        let (mut zone, shard, id) = transfer_behind_a_renamed_standby();
        zone.exit = Some(id);
        zone.exit_status = ExitStatus::Draining;
        let survey = zone.step();
        assert_eq!(held_on(&zone, &survey), BTreeSet::from([shard]), "{name}");
        let own = zone.owner_entry();
        let entry = build(&zone.record());
        assert_eq!(entry.held_shape(), Some(shape), "{name}");
        assert_eq!(
            (entry.shard, entry.volume, entry.tenure, entry.exit),
            (shard, own.volume, own.tenure, None),
            "{name}: on the active volume at the admitted tenure, with no exit"
        );
        let survey = step_reporting(&mut zone, &[entry]);
        let view = survey.observation().zone.as_ref().unwrap();
        let owner = (view.hosts.iter()).find(|view| view.entry.host == host(OWNER));
        let owner = owner.unwrap();
        let report = owner.report.as_deref().unwrap();
        assert_eq!(
            (owner.verdict, owner.answered, report.entries.len()),
            (live, true, 1),
            "{name}: the owner reads live under a fresh report that holds the one entry"
        );
        read.push((name, held_on(&zone, &survey)));
        expected.push((name, BTreeSet::from([shard])));
        zone.exit = None;
        let survey = zone.step();
        assert_eq!(
            held_on(&zone, &survey),
            BTreeSet::new(),
            "{name}: the owner's own entry with no exit ends the hold"
        );
    }
    assert_eq!(
        read, expected,
        "no final entry of a held incarnation shows anything of the exit the owner reported"
    );
}

#[test]
fn a_failed_read_of_the_owner_s_report_keeps_the_shard_held_over_an_earlier_report_that_shows_no_exit()
 {
    use std::collections::BTreeSet;
    type Plant = fn(&mut Zone);
    fn published(zone: &mut Zone) -> &mut Vec<u8> {
        let bytes = zone.fixture.world.reports.get_mut(&host(OWNER));
        bytes.expect("the owner's publication")
    }
    let rows: [(&str, Plant, bool); 4] = [
        (
            "a source that gives no answer",
            |zone| {
                zone.fixture.world.faults.reports.insert(host(OWNER));
            },
            false,
        ),
        (
            "a report under another schema",
            |zone| published(zone)[4..6].copy_from_slice(&u16::MAX.to_be_bytes()),
            true,
        ),
        (
            "a report whose seal does not verify",
            |zone| *published(zone).last_mut().expect("a sealed report") ^= 1,
            true,
        ),
        (
            "a source that holds no publication",
            |zone| {
                zone.fixture.world.reports.remove(&host(OWNER));
            },
            true,
        ),
    ];
    let live = crate::failover::zone_loop::evidence::HostEvidence::Live;
    let owner_of = |survey: &Survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        let owner = (view.hosts.iter()).find(|view| view.entry.host == host(OWNER));
        let owner = owner.unwrap();
        let exits = owner.report.as_deref().expect("a held report");
        let exits = exits.entries.iter().filter(|entry| entry.exit.is_some());
        (owner.verdict, owner.answered, owner.read, exits.count())
    };
    let mut read = Vec::new();
    let mut expected = Vec::new();
    for (name, plant, answered) in rows {
        let (mut zone, shard, id) = transfer_behind_a_renamed_standby();
        let survey = zone.step();
        assert_eq!(owner_of(&survey), (live, true, true, 0), "{name}");
        assert_eq!(held_on(&zone, &survey), BTreeSet::new(), "{name}");
        let survey = zone.surveyed();
        assert_eq!(
            (owner_of(&survey), held_on(&zone, &survey)),
            ((live, true, true, 0), BTreeSet::new()),
            "{name}: a repeat of the accepted report's bytes is a read of that report"
        );
        zone.exit = Some(id);
        zone.exit_status = ExitStatus::Draining;
        zone.publish();
        plant(&mut zone);
        let survey = zone.surveyed();
        assert_eq!(
            owner_of(&survey),
            (live, answered, false, 0),
            "{name}: the owner reads live under its earlier report, which shows no exit"
        );
        read.push((name, held_on(&zone, &survey)));
        expected.push((name, BTreeSet::from([shard])));
        zone.fixture.world.faults.reports.clear();
        let survey = zone.step();
        assert_eq!(
            (owner_of(&survey), held_on(&zone, &survey)),
            ((live, true, true, 1), BTreeSet::from([shard])),
            "{name}: the report the next tick reads shows the drain"
        );
    }
    assert_eq!(
        read, expected,
        "a report the tick could not read shows nothing of what the owner took since"
    );
}

#[test]
fn the_hold_reads_the_exit_of_the_owner_s_entry_on_the_active_volume_in_either_order_of_two_entries()
 {
    use std::collections::BTreeSet;
    let (mut zone, shard, id) = transfer_behind_a_renamed_standby();
    let exit = |status| {
        Some(Exit {
            operation: id,
            status,
        })
    };
    let resumed = ExitStatus::Resumed(Resume::Standby);
    let active = |zone: &Zone, status| VolumeEntry {
        exit: exit(status),
        ..zone.owner_entry()
    };
    let elsewhere = |zone: &Zone, status| VolumeEntry {
        volume: volume(2),
        exit: exit(status),
        ..zone.owner_entry()
    };
    let rows = [
        (ExitStatus::Draining, resumed, BTreeSet::from([shard])),
        (resumed, ExitStatus::Draining, BTreeSet::new()),
    ];
    for (on_active, on_other, held) in rows {
        let (own, other) = (active(&zone, on_active), elsewhere(&zone, on_other));
        for entries in [[other, own], [own, other]] {
            let survey = step_reporting(&mut zone, &entries);
            let view = survey.observation().zone.as_ref().unwrap();
            let owner = (view.hosts.iter()).find(|view| view.entry.host == host(OWNER));
            let report = owner.unwrap().report.as_deref().unwrap();
            let order: Vec<_> = report.entries.iter().map(|entry| entry.volume).collect();
            assert_eq!(order, entries.map(|entry| entry.volume));
            assert_eq!(
                held_on(&zone, &survey),
                held,
                "the active volume's entry reads {on_active:?}, in the order {order:?}"
            );
        }
    }
}

#[test]
fn the_zone_status_carries_no_gate_until_the_phase_opens() {
    let mut zone = Zone::new();
    let closed = zone.step();
    assert_eq!(gate_pair(&closed), None);
    zone.open(100);
    zone.step();
    let held = zone.step();
    assert_eq!(
        gate_pair(&held),
        Some((State::Held, Some(Reason::Rebuilding)))
    );
    zone.rebuild(Vec::new());
    zone.step();
    let idle = zone.step();
    assert_eq!(gate_pair(&idle), Some((State::Idle, Some(Reason::NoWave))));
}

/// A whole survey of a phase that has run no deploy phase publishes `Held` with `Rebuilding`, stores no outcome and
/// leaves the hold-alarm timer unstarted. The first deploy phase stores the first outcome and starts the timer, so
/// its outcome carries no alarm however long after the survey it runs.
#[test]
fn the_first_survey_of_an_opened_or_reopened_phase_carries_its_gate() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.publish();
    let opened = zone.survey();
    assert_eq!(
        gate_pair(&opened),
        Some((State::Held, Some(Reason::Rebuilding)))
    );
    assert_eq!(
        zone.fixture.zone.deployed(),
        None,
        "the survey of an opened phase stores no outcome"
    );
    // No deploy phase followed that survey. The next tick runs one hold-alarm bound of `gate_bounds` later.
    zone.now_us += 300 * S;
    zone.step();
    let first = zone.fixture.zone.deployed().unwrap();
    assert_eq!(
        (first.state, first.reason, first.hold_alarm),
        (State::Held, Some(Reason::Rebuilding), false),
        "the hold-alarm timer starts at the first deploy phase, not at the survey before it"
    );
    zone.rebuild(Vec::new());
    zone.step();
    let idle = zone.step();
    assert_eq!(gate_pair(&idle), Some((State::Idle, Some(Reason::NoWave))));
    zone.open(200);
    zone.publish();
    let survey = zone.survey();
    assert_eq!(
        zone.fixture.zone.deployed(),
        None,
        "the survey of a reopened phase stores no outcome"
    );
    let reopened = zone.actuated(survey);
    assert_eq!(
        gate_pair(&reopened),
        Some((State::Held, Some(Reason::Rebuilding)))
    );
}

#[test]
fn a_survey_publishes_one_deploy_phase_s_reading_whole_across_a_rebuild_and_a_tick_that_change_it()
{
    use crate::failover::rollout::{Abandoned, Action, ActionKind, GateReading, Installed};
    let mut zone = Zone::new();
    for number in 1..=zone.fixture.hosts {
        zone.fixture.digests.insert(number, OLD);
    }
    zone.fixture.digests.insert(TARGET, NEW);
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(1, 1, 10 * S, 600 * S, 10 * S, 30 * S, 0, u64::MAX).unwrap();
    let opened = (zone.fixture.zone).open_served(&gate, bounds, deadline(), 100);
    assert_eq!(opened, Ok(()));
    zone.step();
    let waiting = GateReading {
        state: State::Held,
        reason: Some(Reason::Rebuilding),
        hold_alarm: false,
        unreleased: 0,
        transfers: 0,
        moves: 0,
        rebuilt: false,
        halt: None,
        abandoned: Vec::new(),
        abandoned_omitted: 0,
        abandoned_rows: 0,
        release: None,
    };
    let record = zone.record();
    let row = Action {
        id: ExitOperation::new([8; 16]).unwrap(),
        host: host(OWNER),
        shard: (record.shard, record.generation, record.attempts),
        volume: record.active,
        kind: ActionKind::Transfer {
            target: host(TARGET),
        },
        seen: Some(([1; 16], 1)),
        admitted_us: zone.now_us,
        retry: 0,
        saved: record.checkpoint.is_some(),
    };
    let moved = (host(BYSTANDER), MoveId::new([1; 16]));
    let rebuilt = (zone.fixture.zone).rebuild_deploy(vec![row], vec![moved], None, zone.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    assert_eq!(
        zone.unreleased(),
        1,
        "the rebuilt gate holds the logged row"
    );
    let abandon = Command::Abandon { id: row.id };
    zone.fixture.zone.command(abandon).unwrap();
    zone.fixture.zone.phased(zone.start()).unwrap();
    (zone.exit, zone.exit_status) = (Some(row.id), ExitStatus::Draining);
    zone.publish();
    let behind = zone.survey();
    assert_eq!(
        behind.status().gate,
        Some(waiting),
        "the survey behind the rebuild publishes the reading of the phase ahead of it"
    );
    zone.actuated(behind);
    let next = zone.step();
    let held = GateReading {
        state: State::Held,
        reason: Some(Reason::Store),
        hold_alarm: true,
        unreleased: 0,
        transfers: 0,
        moves: 1,
        rebuilt: true,
        halt: None,
        abandoned: vec![Abandoned {
            id: row.id,
            host: host(OWNER),
            shard: record.shard,
            generation: record.generation,
            attempts: record.attempts,
            exiting: Some(true),
        }],
        abandoned_omitted: 0,
        abandoned_rows: 1,
        release: Some(Installed {
            release: 1,
            target: NEW,
            until_us: u64::MAX,
            on_target: Some(1),
            canary_released: false,
            color: zone.owner_color(),
            done: Vec::new(),
        }),
    };
    assert_eq!(next.status().gate, Some(held));
}

#[test]
fn the_listing_hold_and_the_detach_settle_floor_are_one_value() {
    assert_eq!(
        crate::failover::reconcile::LISTING_HOLD_US,
        crate::failover::zone_loop::config::DETACH_SETTLE_FLOOR_US
    );
}

impl Zone {
    fn sealed(&mut self) -> crate::failover::report::status::ZonePart {
        let owner = self.owner_entry();
        let standby = self.standby_entry();
        for number in 1..=self.fixture.hosts {
            let entries: &[VolumeEntry] = match number {
                OWNER => core::slice::from_ref(&owner),
                TARGET => core::slice::from_ref(&standby),
                _ => &[],
            };
            self.fixture.publish(number, entries);
        }
        let directory = Ok(self.fixture.directory());
        let tick = (self.fixture.zone).tick(directory, &mut self.fixture.world, self.now_us);
        let gate = StandbyGate::qualified();
        one_gate_answer(&self.fixture.zone, &tick.survey, self.now_us);
        let world = &mut self.fixture.world;
        (self.fixture.zone)
            .actuate(&gate, &tick.survey, self.now_us, world)
            .unwrap();
        self.now_us += 10 * S;
        tick.part
    }

    fn unread(&mut self) -> Survey {
        let survey = (self.fixture.zone).survey(
            Err(crate::failover::zone_loop::sources::Unreachable),
            &mut self.fixture.world,
            self.now_us,
        );
        let gate = StandbyGate::qualified();
        one_gate_answer(&self.fixture.zone, &survey, self.now_us);
        let world = &mut self.fixture.world;
        (self.fixture.zone)
            .actuate(&gate, &survey, self.now_us, world)
            .unwrap();
        self.now_us += 10 * S;
        survey
    }
}

/// Every copy of the first zone's request reads `Unknown`, so with a 10 s tick and a 20 s resend interval a resend
/// falls due 20 s after each copy. A host that is neither the shard's owner nor its standby suspects itself for three
/// ticks after the first copy, which holds the gate and fails no admission check of the transfer: the resend due on
/// the second of them leaves on the tick the hold clears. The first zone sends its final copy 600 s after its first.
#[test]
fn a_halted_or_held_gate_resends_nothing_and_a_delivered_request_is_final() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let deliveries = &mut zone.fixture.world.deliveries;
    deliveries.extend([Delivery::Unknown; 80]);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    assert_eq!(zone.requests().len(), 1);
    let ticks = |zone: &mut Zone, count: usize| {
        let mut ticks = Vec::new();
        for _ in 0..count {
            zone.step();
            let outcome = zone.fixture.zone.deployed().unwrap();
            ticks.push((zone.requests().len(), outcome.state, outcome.reason));
        }
        ticks
    };
    zone.fixture.suspects.insert(BYSTANDER, 1);
    let hold = (1, State::Held, Some(Reason::Hosts));
    assert_eq!(ticks(&mut zone, 3), [hold, hold, hold]);
    zone.fixture.suspects.remove(&BYSTANDER);
    assert_eq!(ticks(&mut zone, 1), [(2, State::Verifying, None)]);
    // The ticks from 60 s to 570 s after the admission.
    ticks(&mut zone, 52);
    let halt = (30, State::Halted, Some(Reason::ProgressUnverified));
    assert_eq!(
        ticks(&mut zone, 7),
        [
            (28, State::Verifying, None),
            (29, State::Verifying, None),
            (29, State::Verifying, None),
            (30, State::Verifying, None),
            halt,
            halt,
            halt,
        ],
        "the copy 600 s behind the first is the last, and the next is due 20 s later, behind the tick of the halt"
    );
    assert_eq!(zone.unreleased(), 1);
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    for _ in 0..10 {
        zone.step();
    }
    assert_eq!(zone.requests().len(), 1);
    assert_eq!(zone.unreleased(), 1);
}

#[test]
fn a_tick_with_an_unread_zone_view_publishes_a_hold_and_keeps_its_commands() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let unread = zone.unread();
    assert_eq!(gate_pair(&unread), Some((State::Held, Some(Reason::Store))));
    assert_eq!(zone.requests().len(), 0);
    zone.step();
    let answered = zone.fixture.zone.deployed().unwrap();
    assert!(
        matches!(answered.decisions[..], [Decision::Admitted(_)]),
        "{answered:?}"
    );
    zone.step();
    assert_eq!(zone.requests().len(), 1);
}

#[test]
fn the_command_queue_refuses_past_its_bound_and_a_closed_phase_refuses_every_command() {
    let mut zone = Zone::new();
    let refused = zone.fixture.zone.phased(resumption());
    assert_eq!(
        refused,
        Err(crate::failover::zone_loop::deploy::CommandRefusal::Closed)
    );
    zone.open(100);
    for _ in 0..crate::failover::zone_loop::deploy::COMMANDS_MAX {
        zone.fixture.zone.phased(resumption()).unwrap();
    }
    assert_eq!(
        zone.fixture.zone.phased(resumption()),
        Err(crate::failover::zone_loop::deploy::CommandRefusal::Full)
    );
    zone.rebuild(Vec::new());
    zone.step();
    let drained = zone.fixture.zone.deployed().unwrap().decisions.len();
    assert_eq!(drained, crate::failover::zone_loop::deploy::COMMANDS_MAX);
    assert_eq!(zone.fixture.zone.phased(resumption()), Ok(()));
    zone.step();
    let next = zone.fixture.zone.deployed().unwrap();
    assert_eq!(next.decisions, [Decision::Accepted]);
}

#[test]
fn a_reopen_at_or_below_the_open_phase_s_second_is_refused() {
    let mut zone = Zone::new();
    zone.open(100);
    let gate = StandbyGate::qualified();
    for started_s in [100, 99] {
        let opened = (zone.fixture.zone).open_served(&gate, gate_bounds(), deadline(), started_s);
        assert_eq!(
            opened,
            Err(crate::failover::zone_loop::deploy::OpenRefusal::Stale),
            "{started_s}"
        );
    }
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    assert_eq!(zone.requests()[0].sequence, Sequence::of(100, 1));
}

#[test]
fn the_sealed_status_carries_the_gate_s_latched_halt() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let mut parts = Vec::new();
    for _ in 0..70 {
        parts.push(zone.sealed());
    }
    let read =
        |part: &crate::failover::report::status::ZonePart| (part.gate_state, part.gate_reason);
    assert_eq!(read(&parts[2]), (Some(State::Verifying), None));
    assert_eq!(
        read(parts.last().unwrap()),
        (Some(State::Halted), Some(Reason::ProgressUnverified))
    );
}

impl Zone {
    /// A zone whose host `unreported` answers each report read with bytes the reader refuses from the loop's
    /// start, so warm-up ends with every source answered and no report of that host accepted.
    fn with_unreported(unreported: u64) -> Self {
        Self::answering(unreported, |_| vec![0xFF; 16])
    }

    /// A zone whose host `unreported` answers each report read of the loop's first twelve ticks with the bytes
    /// `answer` returns for the tick, and publishes nothing for the three ticks after them.
    fn answering(unreported: u64, answer: impl Fn(&mut Fixture) -> Vec<u8>) -> Self {
        let mut fixture = roomy_fixture(4, 1);
        let listing = fixture.listing.as_mut().unwrap();
        for entry in &mut listing.hosts {
            entry.placement.color = Color(u16::from(entry.host.get() % 2 == 1));
        }
        for step in 0..12 {
            for number in 1..=fixture.hosts {
                fixture.publish(number, &[]);
            }
            let bytes = answer(&mut fixture);
            fixture.world.reports.insert(host(unreported), bytes);
            let directory = Ok(fixture.directory());
            (fixture.zone).survey(directory, &mut fixture.world, START + step * 10 * S);
        }
        designate_all(&mut fixture);
        let mut zone = Self {
            fixture,
            now_us: START + 200 * S,
            silent: vec![unreported],
            exit: None,
            exit_status: ExitStatus::Received,
            unlisted: false,
            bystander: None,
            sibling: None,
            serving: Serving::Serving,
            nominates: None,
        };
        for _ in 0..3 {
            zone.step();
        }
        zone
    }

    fn instance_state(&mut self, number: u64, state: InstanceState) {
        let listed = self.fixture.world.instances.iter_mut();
        let found = listed
            .into_iter()
            .find(|listed| listed.instance == instance(number))
            .unwrap();
        found.state = state;
    }
}

#[test]
fn an_owner_whose_fresh_report_the_listing_contradicts_admits_no_handoff() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    zone.instance_state(OWNER, InstanceState::Stopping);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let survey = zone.step();
    let owner = (survey.observation().zone.as_ref().unwrap().hosts.iter())
        .find(|view| view.entry.host == host(OWNER))
        .unwrap()
        .verdict;
    assert_eq!(
        owner,
        crate::failover::zone_loop::evidence::HostEvidence::Conflict
    );
    let refused = zone.fixture.zone.deployed().unwrap();
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Stale)]);
    assert_eq!(zone.requests().len(), 0);
}

#[test]
fn an_unknown_delivery_is_resent_only_while_its_standby_still_reports_the_shard() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.world.deliveries.push_back(Delivery::Unknown);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    assert_eq!(zone.requests().len(), 1);
    zone.unlisted = true;
    for _ in 0..6 {
        zone.step();
    }
    assert_eq!(zone.requests().len(), 1);
    assert_eq!(zone.unreleased(), 1);
    zone.unlisted = false;
    for _ in 0..2 {
        zone.step();
    }
    let requests = zone.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].operation, requests[0].operation);
    assert!(requests[1].sequence > requests[0].sequence);
}

#[test]
fn a_rebuilt_log_with_two_rows_on_one_host_sends_neither() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    let first = *zone
        .fixture
        .zone
        .deploy
        .as_ref()
        .unwrap()
        .gate()
        .unreleased()
        .next()
        .unwrap();
    let second = crate::failover::rollout::Action {
        id: ExitOperation::new([8; 16]).unwrap(),
        ..first
    };
    zone.open(200);
    zone.rebuild(vec![first, second]);
    for _ in 0..4 {
        zone.step();
    }
    assert_eq!(zone.requests().len(), 1);
    assert_eq!(zone.unreleased(), 2);
}

#[test]
fn a_host_with_no_accepted_report_since_the_loop_s_start_holds_a_handoff_until_it_reports() {
    let mut zone = Zone::with_unreported(4);
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let held = zone.step();
    assert!(!held.status().holds.warm_up);
    let refused = zone.fixture.zone.deployed().unwrap();
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Rebuilding)]);
    assert_eq!(zone.requests().len(), 0);
    zone.silent.clear();
    zone.step();
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let admitted = zone.fixture.zone.deployed().unwrap();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    zone.step();
    assert_eq!(zone.requests().len(), 1);
}

#[test]
fn a_reopen_over_an_unhalted_gate_is_refused_while_a_handoff_waits_and_passes_behind_its_decision()
{
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let first = zone.fixture.zone.deployed().unwrap().clone();
    let [Decision::Admitted(action)] = first.decisions[..] else {
        panic!("{first:?}");
    };
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let gate = StandbyGate::qualified();
    let refused = (zone.fixture.zone).open_served(&gate, gate_bounds(), deadline(), 200);
    assert_eq!(refused, Err(OpenRefusal::Queued));
    assert_eq!(zone.unreleased(), 1, "the refused reopen keeps the gate");
    zone.step();
    let copy = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(copy.decisions, [Decision::Admitted(action)]);
    assert_eq!(
        copy.admitted,
        [],
        "the gate answers the copy from its receipt"
    );
    zone.open(200);
    assert_eq!(zone.unreleased(), 0, "the reopened phase holds a new gate");
}

#[test]
fn a_reopen_over_an_unhalted_gate_is_refused_for_a_queued_handoff_start_or_rollback_alone() {
    let gate = StandbyGate::qualified();
    let reopened = |command: Command| {
        let mut zone = Zone::new();
        zone.open(100);
        zone.fixture.zone.phased(command).unwrap();
        (zone.fixture.zone).open_served(&gate, gate_bounds(), deadline(), 200)
    };
    let handoff = Zone::new().handoff(7);
    for command in [handoff, start_of(Color(1)), rollback_of(Color(1))] {
        let refused = reopened(command.clone());
        assert_eq!(refused, Err(OpenRefusal::Queued), "{command:?}");
    }
    let unknown = Command::Abandon {
        id: ExitOperation::new([9; 16]).unwrap(),
    };
    for command in [unknown, resumption()] {
        assert_eq!(reopened(command.clone()), Ok(()), "{command:?}");
    }
}

#[test]
fn a_reopen_over_a_halted_gate_keeps_a_queued_handoff() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let first = zone.fixture.zone.deployed().unwrap().clone();
    let [Decision::Admitted(action)] = first.decisions[..] else {
        panic!("{first:?}");
    };
    for _ in 0..70 {
        zone.step();
    }
    let halt = Some(Reason::ProgressUnverified);
    assert_eq!(zone.fixture.zone.gate().unwrap().halt(), halt);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.open(200);
    zone.rebuild(vec![action]);
    zone.step();
    let copy = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(copy.decisions, [Decision::Admitted(action)]);
    assert_eq!(copy.admitted, []);
    assert_eq!(zone.fixture.zone.gate().unwrap().halt(), halt);
}

#[test]
fn a_reopened_phase_keeps_the_queued_commands_and_a_resend_past_the_progress_bound_is_refused() {
    let mut zone = Zone::new();
    zone.open(100);
    let unknown = Command::Abandon {
        id: ExitOperation::new([9; 16]).unwrap(),
    };
    zone.fixture.zone.command(unknown).unwrap();
    zone.open(200);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.rebuild(Vec::new());
    zone.step();
    let answered = zone.fixture.zone.deployed().unwrap();
    assert!(
        matches!(
            answered.decisions[..],
            [Decision::Refused(Reason::Unknown), Decision::Admitted(_)]
        ),
        "{answered:?}"
    );
    let gate = StandbyGate::qualified();
    let short = Bounds::new(1, 1, S, 15 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let refused = (zone.fixture.zone).open_served(&gate, short, deadline(), 300);
    assert_eq!(refused, Err(OpenRefusal::RetryWindow));
    assert_eq!(zone.unreleased(), 1);
}

#[test]
fn an_open_whose_longest_life_is_at_most_one_tick_is_refused_and_leaves_the_phase_closed() {
    use crate::failover::zone_loop::deploy::OpenRefusal;
    let mut zone = Zone::new();
    let gate = StandbyGate::qualified();
    let with_life =
        |life_us: u64| Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, life_us).unwrap();
    for life_us in [1, 10 * S - 1, 10 * S] {
        let refused = (zone.fixture.zone).open_served(&gate, with_life(life_us), deadline(), 100);
        assert_eq!(
            (refused, zone.fixture.zone.rebuilt()),
            (Err(OpenRefusal::Life), None),
            "a longest life of {life_us} us under a tick of 10 s: an authorization taken on one tick has ended by the next"
        );
    }
    let opened = (zone.fixture.zone).open_served(&gate, with_life(10 * S + 1), deadline(), 100);
    assert_eq!((opened, zone.fixture.zone.rebuilt()), (Ok(()), Some(false)));
}

#[test]
fn a_start_under_a_finite_authorization_sends_its_restart_inside_the_longest_life() {
    fn until(zone: &Zone, until_us: u64) -> Command {
        match zone.start() {
            Command::Start {
                release,
                authorization,
                ..
            } => Command::Start {
                order: mint(),
                release,
                authorization: crate::failover::rollout::Authorization {
                    until_us,
                    ..authorization
                },
            },
            other => other,
        }
    }
    let life_us = 60 * S;
    let mut zone = Zone::new();
    for number in 1..=zone.fixture.hosts {
        zone.fixture.digests.insert(number, OLD);
    }
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, life_us).unwrap();
    let opened = (zone.fixture.zone).open_served(&gate, bounds, deadline(), 100);
    assert_eq!(opened, Ok(()));
    zone.rebuild(Vec::new());
    zone.step();
    let beyond = until(&zone, zone.now_us + life_us + 1);
    zone.fixture.zone.phased(beyond).unwrap();
    zone.step();
    let refused = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(
        refused.decisions,
        [Decision::Refused(Reason::Authorization)],
        "one microsecond beyond the longest life above the deciding tick's clock"
    );
    let inside = until(&zone, zone.now_us + life_us);
    zone.fixture.zone.phased(inside).unwrap();
    zone.step();
    let started = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(started.decisions, [Decision::Accepted]);
    for _ in 0..2 {
        zone.step();
    }
    let kinds: Vec<Kind> = zone.requests().iter().map(|request| request.kind).collect();
    assert_eq!(
        kinds,
        [Kind::Restart],
        "the restart's first copy reaches the sink while the authorization is current"
    );
}

/// A later directory omits the zone's one shard, whose stored record still names its owner. The loop's view holds
/// no inventory of the records outside the directory's shards, so the gate refuses the move of that owner, and of
/// every other host, `Inventory` and records none.
#[test]
fn a_host_move_is_refused_on_the_loop_s_view_which_reads_the_directory_s_shards_alone() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let listing = zone.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.shards.clear();
    zone.step();
    assert_eq!(zone.record().owner, host(OWNER));
    let id = MoveId::new([7; 16]);
    for number in [OWNER, TARGET] {
        let host = host(number);
        let command = Command::HostMove { host, id };
        zone.fixture.zone.phased(command).unwrap();
    }
    zone.step();
    let answered = zone.fixture.zone.deployed().unwrap().clone();
    let refused = Decision::Refused(Reason::Inventory);
    assert_eq!(answered.decisions, [refused, refused]);
    assert_eq!(zone.fixture.zone.gate().unwrap().host_moves().count(), 0);
    assert_eq!(zone.record().owner, host(OWNER));
}

#[test]
fn a_reopened_phase_takes_an_omitted_shard_s_baseline_and_reads_a_removal_at_the_view_s_version() {
    use crate::failover::rollout::Kept;
    let mut zone = Zone::new();
    let read = |zone: &Zone| {
        let handed = zone.fixture.zone.handover().is_some();
        (handed, zone.fixture.zone.rebuilt())
    };
    assert_eq!(
        read(&zone),
        (false, None),
        "a closed phase hands on no record and reads no rebuild"
    );
    zone.open(100);
    assert_eq!(
        read(&zone),
        (false, Some(false)),
        "an open phase hands on no record ahead of its gate's first rebuild, and reads the rebuild wait"
    );
    zone.rebuild(Vec::new());
    assert_eq!(
        read(&zone),
        (true, Some(true)),
        "a gate whose first rebuild succeeded hands on its record"
    );
    zone.step();
    let record = zone.record();
    let listing = zone.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.shards.clear();
    let version = listing.version;
    zone.step();
    let owners = |zone: &Zone| -> Vec<Kept> { zone.fixture.zone.gate().unwrap().kept().collect() };
    let baseline = Kept {
        shard: record.shard,
        owner: record.owner,
        generation: record.generation,
        attempts: record.attempts,
        marked: true,
        taken: None,
    };
    assert_eq!(owners(&zone), [baseline]);
    let handed = zone.fixture.zone.handover().unwrap();
    zone.open(200);
    zone.step();
    assert_eq!(owners(&zone), []);
    assert_eq!(
        read(&zone),
        (false, Some(false)),
        "the gate of a reopen over a gate with no halt hands on no record ahead of its first rebuild"
    );
    let rebuilt = (zone.fixture.zone).rebuild_deploy(Vec::new(), Vec::new(), handed, zone.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    assert_eq!(owners(&zone), [baseline]);
    let removals = |zone: &mut Zone| {
        for directory in [version - 1, version] {
            let shard = record.shard;
            let command = Command::Removed { shard, directory };
            zone.fixture.zone.phased(command).unwrap();
        }
        zone.step();
        zone.fixture.zone.deployed().unwrap().clone()
    };
    let carried = removals(&mut zone);
    let rebuilding = Decision::Refused(Reason::Rebuilding);
    assert_eq!(
        carried.decisions, [rebuilding; 2],
        "the new gate's first phase behind its rebuild"
    );
    let answered = removals(&mut zone);
    let unknown = Decision::Refused(Reason::Unknown);
    let listed = Decision::Refused(Reason::Inventory);
    assert_eq!(answered.decisions, [unknown, listed]);
    assert_eq!(owners(&zone), [baseline]);
    zone.unlisted = true;
    let listing = zone.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.hosts[OWNER as usize - 1].state = DirectoryState::Retired;
    let directory = listing.version;
    let shard = record.shard;
    let command = Command::Removed { shard, directory };
    zone.fixture.zone.phased(command).unwrap();
    zone.step();
    let retired = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(retired.decisions, [listed]);
    assert_eq!(owners(&zone), [baseline]);
}

#[test]
fn a_reopened_phase_decides_a_queued_handoff_behind_the_controller_s_standing_moves() {
    let mut zone = Zone::new();
    let target = host(TARGET);
    let id = MoveId::new([7; 16]);
    zone.open(100);
    zone.restore(vec![(target, id)]);
    zone.step();
    zone.open(200);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.restore(vec![(target, id)]);
    zone.step();
    let answered = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(answered.decisions, [Decision::Refused(Reason::HostMove)]);
    assert_eq!(answered.admitted, []);
    let standing: Vec<_> = (zone.fixture.zone.gate().unwrap().host_moves())
        .map(|held| (held.host, held.id, held.read_us))
        .collect();
    assert_eq!(standing, [(target, id, None)]);
    zone.step();
    assert_eq!((zone.unreleased(), zone.requests().len()), (0, 0));
    let ended = Command::HostMoved { host: target, id };
    zone.fixture.zone.command(ended).unwrap();
    zone.fixture.zone.command(zone.handoff(8)).unwrap();
    zone.step();
    let freed = zone.fixture.zone.deployed().unwrap().clone();
    assert!(
        matches!(
            freed.decisions[..],
            [Decision::Accepted, Decision::Admitted(_)]
        ),
        "{freed:?}"
    );
    zone.step();
    assert_eq!((zone.unreleased(), zone.requests().len()), (1, 1));
}

#[test]
fn a_handoff_beside_a_restored_move_is_refused_store_on_the_loop_s_view() {
    let mut zone = Zone::new();
    let gate = StandbyGate::qualified();
    let two_hosts = Bounds::new(2, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let opened = (zone.fixture.zone).open_served(&gate, two_hosts, deadline(), 100);
    assert_eq!(opened, Ok(()));
    let moved = host(BYSTANDER);
    let id = MoveId::new([7; 16]);
    zone.restore(vec![(moved, id)]);
    zone.step();
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let answered = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(answered.decisions, [Decision::Refused(Reason::Store)]);
    assert_eq!(answered.admitted, []);
    let standing: Vec<_> = (zone.fixture.zone.gate().unwrap().host_moves())
        .map(|held| (held.host, held.read_us, held.current))
        .collect();
    assert_eq!(standing, [(moved, None, false)]);
    zone.step();
    assert_eq!((zone.unreleased(), zone.requests().len()), (0, 0));
    let ended = Command::HostMoved { host: moved, id };
    zone.fixture.zone.command(ended).unwrap();
    zone.fixture.zone.command(zone.handoff(8)).unwrap();
    zone.step();
    let freed = zone.fixture.zone.deployed().unwrap().clone();
    assert!(
        matches!(
            freed.decisions[..],
            [Decision::Accepted, Decision::Admitted(_)]
        ),
        "{freed:?}"
    );
    zone.step();
    assert_eq!((zone.unreleased(), zone.requests().len()), (1, 1));
}

#[test]
fn a_restored_transfer_beside_a_restored_move_is_sent_only_after_the_move_ends() {
    let mut zone = Zone::new();
    let gate = StandbyGate::qualified();
    let two_hosts = Bounds::new(2, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let opened = (zone.fixture.zone).open_served(&gate, two_hosts, deadline(), 100);
    assert_eq!(opened, Ok(()));
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let live = zone.fixture.zone.gate().unwrap();
    let log: Vec<_> = live.unreleased().copied().collect();
    assert_eq!((log.len(), zone.requests().len()), (1, 0));
    let reopened = (zone.fixture.zone).open_served(&gate, two_hosts, deadline(), 200);
    assert_eq!(reopened, Ok(()));
    let moved = host(BYSTANDER);
    assert!(log[0].host != moved && log[0].host == host(OWNER));
    let id = MoveId::new([7; 16]);
    let moves = vec![(moved, id)];
    let rebuilt = (zone.fixture.zone).rebuild_deploy(log.clone(), moves, None, zone.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    for _ in 0..2 {
        zone.step();
        assert_eq!((zone.unreleased(), zone.requests().len()), (1, 0));
        let held = zone.fixture.zone.deployed().unwrap().clone();
        assert_eq!(
            (held.state, held.reason),
            (State::Held, Some(Reason::Store))
        );
    }
    let ended = Command::HostMoved { host: moved, id };
    zone.fixture.zone.command(ended).unwrap();
    zone.step();
    let freed = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(freed.decisions, [Decision::Accepted]);
    let requests = zone.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].operation, log[0].id);
    assert_eq!(zone.unreleased(), 1);
}

#[test]
fn an_unread_tick_publishes_no_decisions_and_a_long_outage_raises_the_hold_alarm() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let mut alarmed = false;
    for _ in 0..40 {
        zone.unread();
        let outcome = zone.fixture.zone.deployed().unwrap();
        assert_eq!(outcome.decisions, []);
        alarmed |= outcome.hold_alarm;
    }
    assert!(alarmed);
    zone.step();
    let answered = zone.fixture.zone.deployed().unwrap();
    assert!(
        matches!(answered.decisions[..], [Decision::Admitted(_)]),
        "{answered:?}"
    );
}

#[test]
fn an_unread_outage_publishes_the_hold_alarm_from_the_survey_at_the_gate_s_bound() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    let published: Vec<(State, bool)> = (0..32)
        .map(|_| {
            let survey = zone.unread();
            let reading = survey.status().gate.clone().expect("an open phase");
            (reading.state, reading.hold_alarm)
        })
        .collect();
    let bound = 300 * S / (10 * S);
    let expected: Vec<(State, bool)> = (0..32).map(|at| (State::Held, at >= bound)).collect();
    assert_eq!(
        published, expected,
        "a bound of 300 s over surveys 10 s apart, counted from the first held one"
    );
}

#[test]
fn a_designation_that_pairs_an_unreleased_host_with_an_owner_in_flight_by_report_is_withheld() {
    let mut zone = Zone::new();
    zone.open(100);
    let record = zone.record();
    let row = crate::failover::rollout::Action {
        id: ExitOperation::new([8; 16]).unwrap(),
        host: host(4),
        shard: (record.shard, record.generation, record.attempts),
        volume: record.active,
        kind: crate::failover::rollout::ActionKind::Transfer { target: host(1) },
        seen: Some(([1; 16], 1)),
        admitted_us: zone.now_us,
        retry: 0,
        saved: record.checkpoint.is_some(),
    };
    zone.rebuild(vec![row]);
    let designate = Step::Designate {
        shard: record.shard,
        host: host(4),
        target: crate::failover::retire::Target::of(&record),
    };
    let resting = Step::Designate {
        shard: record.shard,
        host: host(TARGET),
        target: crate::failover::retire::Target::of(&record),
    };
    let mut withheld = Vec::new();
    for exiting in [false, true] {
        zone.exit = exiting.then(|| ExitOperation::new([9; 16]).unwrap());
        let survey = zone.step();
        let mut plan = survey.plan().clone();
        plan.steps = vec![designate, resting];
        let deploy = zone.fixture.zone.deploy.as_ref();
        crate::failover::zone_loop::deploy::withhold(deploy, survey.observation(), &mut plan);
        assert!(
            plan.steps.contains(&resting),
            "a designation of a host out of flight goes ahead"
        );
        withheld.push(!plan.steps.contains(&designate));
    }
    assert_eq!(withheld, [false, true]);
    zone.instance_state(OWNER, InstanceState::Terminated);
    zone.silent.push(OWNER);
    let lost = crate::failover::zone_loop::evidence::HostEvidence::Lost;
    let survey = (0..12)
        .map(|_| zone.step())
        .find(|survey| {
            let view = survey.observation().zone.as_ref().unwrap();
            let owner = view
                .hosts
                .iter()
                .find(|view| view.entry.host == host(OWNER));
            owner.unwrap().verdict == lost
        })
        .expect("the terminated owner reads lost");
    let mut plan = survey.plan().clone();
    plan.steps = vec![designate];
    let deploy = zone.fixture.zone.deploy.as_ref();
    crate::failover::zone_loop::deploy::withhold(deploy, survey.observation(), &mut plan);
    assert_eq!(
        plan.steps,
        [designate],
        "a lost owner's shard takes its designation"
    );
}

#[test]
fn a_designation_of_a_former_owner_goes_ahead_once_the_record_passed_its_planned_exit() {
    let mut zone = Zone::new();
    zone.open(100);
    let record = zone.record();
    let row = crate::failover::rollout::Action {
        id: ExitOperation::new([8; 16]).unwrap(),
        host: host(OWNER),
        shard: (record.shard, record.generation, record.attempts),
        volume: record.active,
        kind: crate::failover::rollout::ActionKind::Transfer {
            target: host(TARGET),
        },
        seen: Some(([1; 16], 1)),
        admitted_us: zone.now_us,
        retry: 0,
        saved: true,
    };
    zone.rebuild(vec![row]);
    let designate = Step::Designate {
        shard: record.shard,
        host: host(BYSTANDER),
        target: crate::failover::retire::Target::of(&record),
    };
    let left = |attempts: u32| VolumeEntry {
        serving: Some(Serving::Withdrawn),
        withdrawal: Some(Withdrawal::Planned),
        exit: Some(Exit {
            operation: ExitOperation::new([9; 16]).unwrap(),
            status: ExitStatus::Withdrawn,
        }),
        ..entry(volume(1).as_str(), 1, record.generation.get(), attempts)
    };
    let mut withheld = Vec::new();
    for attempts in [record.attempts, record.attempts - 1] {
        zone.bystander = Some(left(attempts));
        for silent in [0, 4] {
            for _ in 0..silent {
                zone.step();
            }
            let survey = zone.step();
            let loop_ = &zone.fixture.zone;
            let silence = loop_.reports.silence(host(BYSTANDER), zone.now_us);
            assert_eq!(silence.silent_us > loop_.bounds.fresh_us(), silent > 0);
            let mut plan = survey.plan().clone();
            plan.steps = vec![designate];
            let deploy = zone.fixture.zone.deploy.as_ref();
            crate::failover::zone_loop::deploy::withhold(deploy, survey.observation(), &mut plan);
            withheld.push(plan.steps.is_empty());
            zone.silent.push(BYSTANDER);
        }
        zone.silent.clear();
    }
    assert_eq!(withheld, [true, true, false, false]);
}

#[test]
fn a_release_past_its_table_bounds_is_refused_before_it_queues() {
    use crate::failover::rollout::{Authorization, Release, Wave};
    use crate::failover::zone_loop::directory::MAX_HOSTS;
    let mut zone = Zone::new();
    zone.open(100);
    let release = |colors: usize, formats: usize| Release {
        id: 1,
        target: [1; 32],
        configuration: [2; 32],
        policy: 1,
        colors: vec![Color(1); colors],
        formats: vec![([1; 32], crate::failover::rollout::FormatSet::current()); formats],
    };
    let start = |release: Release| Command::Start {
        order: mint(),
        authorization: Authorization {
            wave: Wave {
                zone: crate::failover::standbys::Zone(1),
                color: Color(1),
            },
            target: release.target,
            until_us: u64::MAX,
        },
        release,
    };
    let oversized = Err(crate::failover::zone_loop::deploy::CommandRefusal::Oversized);
    assert_eq!(
        zone.fixture.zone.phased(start(release(MAX_HOSTS + 1, 1))),
        oversized
    );
    assert_eq!(
        zone.fixture.zone.phased(start(release(1, MAX_HOSTS + 2))),
        oversized
    );
    assert_eq!(
        zone.fixture
            .zone
            .phased(start(release(MAX_HOSTS, MAX_HOSTS + 1))),
        Ok(())
    );
}

#[test]
fn an_unread_tick_after_a_halt_publishes_the_halt_and_raises_no_hold_alarm() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    for _ in 0..70 {
        zone.step();
    }
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!((outcome.state, outcome.reason), halted);
    for _ in 0..40 {
        let unread = zone.unread();
        assert_eq!(gate_pair(&unread), Some(halted));
        let outcome = zone.fixture.zone.deployed().unwrap();
        assert_eq!(
            (outcome.state, outcome.reason, outcome.hold_alarm),
            (halted.0, halted.1, false)
        );
    }
}

#[test]
fn a_refused_rebuild_reads_rebuilding_over_a_latched_halt_that_a_rebuild_and_a_reopen_keep() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    for _ in 0..70 {
        zone.step();
    }
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!((outcome.state, outcome.reason), halted);
    let twice = vec![
        (host(1), MoveId::new([7; 16])),
        (host(1), MoveId::new([8; 16])),
    ];
    let failed = (zone.fixture.zone).rebuild_deploy(Vec::new(), twice, None, zone.now_us);
    let conflict = crate::failover::rollout::RebuildError::Move(host(1));
    assert_eq!(failed, Some(Err(conflict)));
    let rebuilding = (State::Held, Some(Reason::Rebuilding));
    let unknown = Command::Abandon {
        id: ExitOperation::new([9; 16]).unwrap(),
    };
    let refused = [Decision::Refused(Reason::Rebuilding)];
    for tick in 0..3 {
        let cached = zone.fixture.zone.deployed().cloned();
        zone.fixture.zone.command(unknown.clone()).unwrap();
        zone.publish();
        let survey = zone.survey();
        let published = if tick == 0 { halted } else { rebuilding };
        assert_eq!(gate_pair(&survey), Some(published), "tick {tick}");
        assert_eq!(
            zone.fixture.zone.deployed().cloned(),
            cached,
            "tick {tick}: a whole survey keeps the cached outcome"
        );
        zone.actuated(survey);
        let outcome = zone.fixture.zone.deployed().unwrap();
        assert_eq!((outcome.state, outcome.reason), rebuilding, "tick {tick}");
        assert_eq!(
            outcome.decisions, refused,
            "tick {tick}: the phase decides the queued command while the rebuild stands refused"
        );
        let gate = zone.fixture.zone.gate().unwrap();
        assert_eq!(gate.halt(), halted.1, "tick {tick}");
    }
    zone.rebuild(Vec::new());
    assert_eq!(zone.fixture.zone.gate().unwrap().halt(), halted.1);
    let survey = zone.step();
    assert_eq!(gate_pair(&survey), Some(rebuilding));
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!((outcome.state, outcome.reason), halted);
    assert_eq!(zone.fixture.zone.gate().unwrap().halt(), halted.1);
    let failed = (zone.fixture.zone).rebuild_deploy(
        Vec::new(),
        vec![
            (host(1), MoveId::new([7; 16])),
            (host(1), MoveId::new([8; 16])),
        ],
        None,
        zone.now_us,
    );
    assert_eq!(failed, Some(Err(conflict)));
    let survey = zone.step();
    assert_eq!(gate_pair(&survey), Some(halted));
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!((outcome.state, outcome.reason), rebuilding);
    zone.open(101);
    assert_eq!(zone.fixture.zone.gate().unwrap().halt(), halted.1);
    assert_eq!(zone.fixture.zone.deployed(), None);
    zone.rebuild(Vec::new());
    let unknown = ExitOperation::new([9; 16]).unwrap();
    zone.fixture
        .zone
        .command(Command::Abandon { id: unknown })
        .unwrap();
    let survey = zone.step();
    assert_eq!(gate_pair(&survey), Some(rebuilding));
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!(outcome.decisions, [Decision::Refused(Reason::Unknown)]);
    assert_eq!((outcome.state, outcome.reason), halted);
}

#[test]
fn a_reopen_over_a_latched_halt_keeps_the_halt_on_the_new_gate_until_a_resume() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    for _ in 0..70 {
        zone.step();
    }
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!((outcome.state, outcome.reason), halted);
    let sent = zone.requests().len();
    zone.open(200);
    assert_eq!(zone.fixture.zone.gate().unwrap().halt(), halted.1);
    zone.fixture.zone.command(zone.handoff(8)).unwrap();
    zone.step();
    let outcome = zone.fixture.zone.deployed().unwrap();
    let rebuilding = (State::Held, Some(Reason::Rebuilding));
    assert_eq!((outcome.state, outcome.reason), rebuilding);
    assert_eq!(outcome.decisions, [Decision::Refused(Reason::Rebuilding)]);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(8)).unwrap();
    zone.step();
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!((outcome.state, outcome.reason), halted);
    assert_eq!(outcome.decisions, [Decision::Refused(Reason::Halted)]);
    let abandoned = ExitOperation::new([7; 16]).unwrap();
    assert_eq!(outcome.abandoned.len(), 1);
    assert_eq!(outcome.abandoned[0].id, abandoned);
    let requests = zone.requests();
    assert_eq!((zone.unreleased(), requests.len()), (0, sent + 1));
    let (record, cancel) = (zone.record(), requests[sent]);
    assert_eq!(
        (cancel.kind, cancel.operation, cancel.sequence),
        (
            Kind::Transfer {
                target: host(OWNER)
            },
            cancel_identity(abandoned),
            Sequence::of(200, 1)
        )
    );
    assert_eq!(
        (cancel.owner, cancel.shard, cancel.generation),
        (host(OWNER), record.shard, record.generation)
    );
    assert_eq!(
        (cancel.attempts, cancel.deadline_us),
        (record.attempts, NonZeroU32::MIN)
    );
    zone.fixture.zone.phased(resumption()).unwrap();
    zone.step();
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!(outcome.decisions, [Decision::Accepted]);
    assert_ne!(outcome.state, State::Halted);
    assert_eq!(zone.fixture.zone.gate().unwrap().halt(), None);
}

#[test]
fn a_rebuilt_gate_reads_its_latched_halt_ahead_of_the_warm_up_of_a_host_with_no_accepted_report() {
    let mut zone = Zone::with_unreported(BYSTANDER);
    zone.open(100);
    let record = zone.record();
    let row = crate::failover::rollout::Action {
        id: ExitOperation::new([8; 16]).unwrap(),
        host: host(OWNER),
        shard: (record.shard, record.generation, record.attempts),
        volume: record.active,
        kind: crate::failover::rollout::ActionKind::Transfer {
            target: host(TARGET),
        },
        seen: Some(([1; 16], 1)),
        admitted_us: zone.now_us,
        retry: 0,
        saved: record.checkpoint.is_some(),
    };
    zone.rebuild(vec![row]);
    let rebuilding = (State::Held, Some(Reason::Rebuilding));
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    let mut read = None;
    for tick in 0..70 {
        let survey = zone.step();
        assert!(!survey.status().holds.warm_up, "tick {tick}");
        let view = survey.observation().zone.as_ref().unwrap();
        let unreported = (view.hosts.iter())
            .find(|seen| seen.entry.host == host(BYSTANDER))
            .unwrap();
        assert!(unreported.report.is_none(), "tick {tick}");
        assert_ne!(
            unreported.entry.state,
            DirectoryState::Retired,
            "tick {tick}"
        );
        let outcome = zone.fixture.zone.deployed().unwrap();
        let reading = (outcome.state, outcome.reason);
        if reading == halted {
            read = Some(tick);
            break;
        }
        assert_eq!(reading, rebuilding, "tick {tick}");
    }
    assert!(
        read.is_some(),
        "the rebuilt gate reads its halt in the warm-up"
    );
    let gate = zone.fixture.zone.gate().unwrap();
    assert!(gate.rebuilt());
    assert_eq!(gate.halt(), halted.1);
    zone.fixture
        .zone
        .command(Command::Abandon { id: row.id })
        .unwrap();
    zone.fixture.zone.phased(resumption()).unwrap();
    zone.step();
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!(outcome.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!((outcome.state, outcome.reason), rebuilding);
}

#[test]
fn a_move_a_successful_rebuild_restores_reads_lapsed_and_its_host_moved_ends_it_in_the_warm_up() {
    let mut zone = Zone::with_unreported(BYSTANDER);
    zone.open(100);
    let id = MoveId::new([7; 16]);
    zone.restore(vec![(host(1), id)]);
    let rebuilding = (State::Held, Some(Reason::Rebuilding));
    let lapsed = [(host(1), id, None)];
    for tick in 0..3 {
        zone.step();
        let outcome = zone.fixture.zone.deployed().unwrap();
        assert_eq!((outcome.state, outcome.reason), rebuilding, "tick {tick}");
        let gate = zone.fixture.zone.gate().unwrap();
        assert!(gate.rebuilt(), "tick {tick}");
        let moves: Vec<_> = (gate.host_moves())
            .map(|held| (held.host, held.id, held.read_us))
            .collect();
        assert_eq!(moves, lapsed, "tick {tick}");
        assert!(zone.fixture.zone.moving().holds(host(1)), "tick {tick}");
    }
    let repeat = Command::HostMove { host: host(1), id };
    zone.fixture.zone.phased(repeat).unwrap();
    zone.step();
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!(outcome.decisions, [Decision::Accepted]);
    let gate = zone.fixture.zone.gate().unwrap();
    let moves: Vec<_> = (gate.host_moves())
        .map(|held| (held.host, held.id, held.read_us))
        .collect();
    assert_eq!(moves, lapsed, "a repeat of the move gives it no time");
    let ended = Command::HostMoved { host: host(1), id };
    zone.fixture.zone.command(ended).unwrap();
    zone.step();
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!(outcome.decisions, [Decision::Accepted]);
    assert_eq!((outcome.state, outcome.reason), rebuilding);
    assert_eq!(zone.fixture.zone.gate().unwrap().host_moves().count(), 0);
    assert_eq!(zone.fixture.zone.moving(), Moves::NONE);
}

#[test]
fn another_host_s_entry_naming_the_operation_stops_no_resend_to_the_owner() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.world.deliveries.push_back(Delivery::Unknown);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    assert_eq!(zone.requests().len(), 1);
    zone.bystander = Some(VolumeEntry {
        role: None,
        serving: None,
        served: None,
        exit: Some(Exit {
            operation: ExitOperation::new([7; 16]).unwrap(),
            status: ExitStatus::Exited,
        }),
        ..zone.owner_entry()
    });
    for _ in 0..3 {
        zone.step();
    }
    let requests = zone.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].operation, requests[0].operation);
    assert_eq!(zone.unreleased(), 1);
}

/// The delivery of the first handoff request is unknown. `spoil` then edits the zone and three ticks pass. The
/// answer holds the count of the requests sent and the delivery verdict of the unreleased handoff.
fn requests_beside(spoil: impl FnOnce(&mut Zone)) -> (usize, Vec<Result<(), Reason>>) {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.world.deliveries.push_back(Delivery::Unknown);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    assert_eq!(zone.requests().len(), 1);
    spoil(&mut zone);
    for _ in 0..3 {
        zone.step();
    }
    let requests = zone.requests();
    assert!(
        requests
            .iter()
            .all(|sent| sent.operation == requests[0].operation)
    );
    assert_eq!(zone.unreleased(), 1);
    zone.publish();
    let survey = zone.survey();
    let [every, _] = (zone.fixture.zone.gate_answers(&survey, zone.now_us)).unwrap();
    (requests.len(), every.1)
}

/// After the first handoff request, the owner reports `Exited` for the same operation on shard 2.
fn requests_sent(state: Option<VolumeState>) -> (usize, Vec<Result<(), Reason>>) {
    requests_beside(|zone| {
        let record = zone.record();
        zone.sibling = Some(VolumeEntry {
            exit: Some(Exit {
                operation: ExitOperation::new([7; 16]).unwrap(),
                status: ExitStatus::Exited,
            }),
            volume_state: state,
            ..entry(
                volume(2).as_str(),
                2,
                record.generation.get(),
                record.attempts,
            )
        });
    })
}

/// After the first handoff request, host `BYSTANDER` reports a volume of shard 2, which the directory omits. The
/// zone listing shows that volume attached to `holders`, and holds no row of it for `None`.
fn requests_beside_a_bystander_s_volume(
    holders: Option<&[u64]>,
) -> (usize, Vec<Result<(), Reason>>) {
    requests_beside(|zone| {
        let record = zone.record();
        let (generation, attempts) = (record.generation.get(), record.attempts);
        zone.bystander = Some(entry(volume(2).as_str(), 2, generation, attempts));
        let Some(holders) = holders else { return };
        let world = &mut zone.fixture.world;
        world.volume(volume(2), in_use());
        for &number in holders {
            world.attach(volume(2), instance(number));
        }
    })
}

#[test]
fn a_listed_attachment_to_a_volume_of_a_shard_the_directory_omits_withholds_the_resend() {
    let withheld = (1, vec![Err(Reason::Inventory)]);
    let unreadable = None;
    for holders in [
        Some(&[BYSTANDER, OWNER][..]),
        Some(&[BYSTANDER, TARGET][..]),
        unreadable,
    ] {
        let answer = requests_beside_a_bystander_s_volume(holders);
        assert_eq!(answer, withheld, "{holders:?}");
    }
    let detached = requests_beside_a_bystander_s_volume(Some(&[BYSTANDER]));
    assert_eq!(detached, (2, vec![Ok(())]));
}

/// When the instance of the retired host `BYSTANDER` reads terminated.
#[derive(Debug, Clone, Copy)]
enum Down {
    Never,
    /// From the tick ahead of the one that first holds the host's report of the volume.
    BeforeItsReport,
    /// From the tick behind the one that first holds that report.
    AfterItsReport,
    /// `BYSTANDER` continues reporting its volumes after the fixture removes its instance from the listing.
    AbsentAndReporting,
}

/// The directory retires `BYSTANDER`. The loop then holds `BYSTANDER`'s report listing a volume of shard 2.
/// The directory omits shard 2. The zone listing shows the reported volume attached to the handoff's target. `down`
/// controls whether and when the loop observes `BYSTANDER` as down relative to its first volume report.
fn requests_beside_a_retired_reporter(down: Down) -> (usize, Vec<Result<(), Reason>>) {
    requests_beside(|zone| {
        let listing = zone.fixture.listing.as_mut().unwrap();
        listing.version += 1;
        listing.hosts[BYSTANDER as usize - 1].state = DirectoryState::Retired;
        match down {
            Down::BeforeItsReport => zone.instance_state(BYSTANDER, InstanceState::Terminated),
            Down::AbsentAndReporting => {
                let listed = &mut zone.fixture.world.instances;
                listed.retain(|listed| listed.instance != instance(BYSTANDER));
            }
            Down::Never | Down::AfterItsReport => {}
        }
        zone.step();
        let record = zone.record();
        let (generation, attempts) = (record.generation.get(), record.attempts);
        zone.bystander = Some(entry(volume(2).as_str(), 2, generation, attempts));
        let survey = zone.step();
        let views = &survey.observation().zone.as_ref().unwrap().hosts;
        let view = views.iter().find(|view| view.entry.host == host(BYSTANDER));
        let ahead = matches!(down, Down::BeforeItsReport | Down::AbsentAndReporting);
        assert_eq!(view.unwrap().down, ahead, "{down:?}");
        match down {
            Down::AbsentAndReporting => {}
            Down::AfterItsReport => {
                zone.silent.push(BYSTANDER);
                zone.instance_state(BYSTANDER, InstanceState::Terminated);
            }
            Down::Never | Down::BeforeItsReport => zone.silent.push(BYSTANDER),
        }
        let world = &mut zone.fixture.world;
        world.volume(volume(2), in_use());
        world.attach(volume(2), instance(TARGET));
    })
}

/// The gate withholds the resend on a retired host's held report.
#[test]
fn a_retired_host_s_held_report_names_the_volume_of_a_shard_the_directory_omits_whatever_its_instance_reads()
 {
    let withheld = (1, vec![Err(Reason::Inventory)]);
    for down in [
        Down::Never,
        Down::AfterItsReport,
        Down::BeforeItsReport,
        Down::AbsentAndReporting,
    ] {
        let answer = requests_beside_a_retired_reporter(down);
        assert_eq!(answer, withheld, "{down:?}");
    }
}

#[test]
fn an_owner_s_entry_of_another_shard_naming_the_operation_stops_no_resend() {
    assert_eq!(requests_sent(Some(VolumeState::Retired)), (2, vec![Ok(())]));
}

#[test]
fn an_owner_s_entry_of_the_shard_at_another_tenure_naming_the_operation_stops_no_resend() {
    let sent = requests_beside(|zone| {
        let record = zone.record();
        zone.sibling = Some(VolumeEntry {
            exit: Some(Exit {
                operation: ExitOperation::new([7; 16]).unwrap(),
                status: ExitStatus::Exited,
            }),
            volume_state: Some(VolumeState::Retired),
            ..entry(
                volume(2).as_str(),
                1,
                record.generation.get(),
                record.attempts - 1,
            )
        });
    });
    assert_eq!(sent, (2, vec![Ok(())]));
}

#[test]
fn an_owner_s_attached_volume_of_a_shard_the_directory_omits_withholds_the_resend() {
    for state in [None, Some(VolumeState::Active)] {
        let withheld = (1, vec![Err(Reason::Inventory)]);
        assert_eq!(requests_sent(state), withheld, "{state:?}");
    }
}

/// The owner resumes the handoff in place and then reports an active volume of a shard the directory omits: the
/// gate withholds the retry and records `State::Held` with `Reason::Inventory`. The status writer seals the tick's
/// zone part, and the status reader reads back the same pair.
#[test]
fn a_retry_refused_on_an_omitted_shard_s_volume_holds_and_seals_held_with_inventory() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    assert_eq!(zone.requests().len(), 1);
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    zone.exit_status = ExitStatus::Resumed(Resume::Deadline);
    zone.step();
    let resumed = zone.fixture.zone.deployed().unwrap();
    assert_eq!(
        (resumed.state, resumed.reason),
        (State::Held, Some(Reason::Resumed))
    );
    let record = zone.record();
    zone.sibling = Some(VolumeEntry {
        volume_state: Some(VolumeState::Active),
        ..entry(
            volume(2).as_str(),
            2,
            record.generation.get(),
            record.attempts,
        )
    });
    for _ in 0..3 {
        zone.step();
    }
    let held = zone.fixture.zone.deployed().unwrap();
    assert_eq!(
        (held.state, held.reason),
        (State::Held, Some(Reason::Inventory))
    );
    zone.publish();
    let directory = Ok(zone.fixture.directory());
    let tick = (zone.fixture.zone).tick(directory, &mut zone.fixture.world, zone.now_us);
    let pair = (Some(State::Held), Some(Reason::Inventory));
    assert_eq!((tick.part.gate_state, tick.part.gate_reason), pair);
    let bytes = crate::failover::report::status::tests::sealed(std::slice::from_ref(&tick.part));
    let accepted = crate::failover::report::status::StatusReader::default()
        .accept(&bytes, crate::failover::report::status::tests::key_of)
        .unwrap();
    let zone_part = &accepted.zones[0];
    assert_eq!((zone_part.gate_state, zone_part.gate_reason), pair);
    assert_eq!(zone.requests().len(), 1);
}

#[test]
fn a_resend_waits_one_report_period_and_one_tick_under_a_shorter_deadline() {
    let mut zone = Zone::new();
    let gate = StandbyGate::qualified();
    let short = NonZeroU32::new(1).unwrap();
    let opened = (zone.fixture.zone).open_served(&gate, gate_bounds(), short, 100);
    assert_eq!(opened, Ok(()));
    zone.rebuild(Vec::new());
    zone.fixture.world.deliveries.push_back(Delivery::Unknown);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let mut sent = Vec::new();
    for _ in 0..4 {
        zone.step();
        sent.push(zone.requests().len());
    }
    assert_eq!(sent, [0, 1, 1, 2]);
}

const OLD: [u8; 32] = super::observe::BUILD;
const NEW: [u8; 32] = [0x1E; 32];

/// A `Start` of release 1 toward `NEW` for `color`, with a format set for `OLD` and `NEW`.
fn start_of(color: Color) -> Command {
    use crate::failover::rollout::{Authorization, FormatSet, Release, Wave};
    let current = FormatSet::current();
    Command::Start {
        order: mint(),
        authorization: Authorization {
            wave: Wave { zone: ZONE, color },
            target: NEW,
            until_us: u64::MAX,
        },
        release: Release {
            id: 1,
            target: NEW,
            configuration: [0x22; 32],
            policy: 1,
            colors: vec![color],
            formats: vec![(OLD, current), (NEW, current)],
        },
    }
}

impl Zone {
    /// The owner host's color.
    fn owner_color(&self) -> Color {
        (self.fixture.directory().hosts().iter())
            .find(|entry| entry.host == host(OWNER))
            .unwrap()
            .placement
            .color
    }

    /// [`start_of`] the owner host's color.
    fn start(&self) -> Command {
        start_of(self.owner_color())
    }

    /// The owner restarts in place: its record's `E` rises by one and its host reports the build `NEW`.
    fn restart_owner(&mut self) {
        let mut client = Client::open(self.fixture.store.clone(), MemLog::default()).unwrap();
        let read = client
            .read::<ShardRecord>(Key::Shard(record_shard()))
            .unwrap();
        client.bump(&read).unwrap();
        self.fixture.digests.insert(OWNER, NEW);
    }
}

#[test]
fn an_admitted_restart_sends_one_restart_request_to_the_owner_and_its_slot_ends_on_the_new_tenure_s_report()
 {
    let mut zone = Zone::new();
    for number in 1..=zone.fixture.hosts {
        zone.fixture.digests.insert(number, OLD);
    }
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    let record = zone.record();
    let before = zone.fixture.commits();
    zone.fixture.zone.phased(zone.start()).unwrap();
    zone.step();
    let started = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(started.decisions, [Decision::Accepted]);
    assert_eq!(started.state, State::Admitting);
    for _ in 0..2 {
        zone.step();
    }
    assert_eq!(
        zone.fixture.commits(),
        before,
        "the deploy phase writes nothing"
    );
    let targets: Vec<u64> = (zone.fixture.world.requests.iter())
        .map(|(to, _)| to.get())
        .collect();
    assert_eq!(targets, [OWNER]);
    let request = zone.requests()[0];
    assert_eq!(request.kind, Kind::Restart);
    assert_eq!(request.operation, started.admitted[0].id);
    assert_eq!(
        (
            request.shard,
            request.generation,
            request.attempts,
            request.owner
        ),
        (
            record.shard,
            record.generation,
            record.attempts,
            host(OWNER)
        )
    );
    assert_eq!(zone.unreleased(), 1);
    zone.restart_owner();
    let mut states = Vec::new();
    for _ in 0..3 {
        let survey = zone.step();
        states.push(gate_pair(&survey));
    }
    assert_eq!(zone.unreleased(), 0);
    assert_eq!(zone.requests().len(), 1);
    assert_eq!(states[2], Some((State::Verifying, None)), "{states:?}");
}

/// The standby nominates the owner behind the admission, once at the record's tenure and once at the attempt below it.
#[test]
fn an_admitted_action_sends_no_request_once_its_owner_s_standby_nominates_the_owner() {
    for (restart, below) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
        let mut zone = Zone::new();
        for number in 1..=zone.fixture.hosts {
            zone.fixture.digests.insert(number, OLD);
        }
        let mut client = Client::open(zone.fixture.store.clone(), MemLog::default()).unwrap();
        let active = Key::Volume(zone.record().active);
        let held = client.read::<VolumeRecord>(active).unwrap();
        let pair = super::survey::standby_pair(held.value(), host(OWNER));
        let bounds = zone.fixture.zone.bounds.bounds();
        let paired = held.value().enroll(host(OWNER), pair, bounds);
        client.replace(&held, paired.unwrap().unwrap()).unwrap();
        zone.open(100);
        zone.rebuild(Vec::new());
        zone.step();
        let command = match restart {
            true => zone.start(),
            false => zone.handoff(7),
        };
        zone.fixture.zone.phased(command).unwrap();
        zone.step();
        assert_eq!((zone.unreleased(), zone.requests().len()), (1, 0));
        zone.nominates = Some((zone.record().attempts - below, FRESH_US));
        zone.step();
        let ended = client.read::<VolumeRecord>(active).unwrap();
        let ended = ended.value().ended(host(OWNER));
        assert_eq!(
            (ended, zone.requests().len()),
            (below == 0, below as usize),
            "restart {restart}, {below} below"
        );
        if ended {
            zone.nominates = None;
            zone.publish();
            let survey = zone.survey();
            let [every, _] = (zone.fixture.zone.gate_answers(&survey, zone.now_us)).unwrap();
            assert_eq!(every.1, [Err(Reason::OwnerNotServing)], "restart {restart}");
            zone.actuated(survey);
            assert_eq!(zone.requests().len(), 0, "restart {restart}");
        }
    }
}

/// A nomination older than the silent window fences no owner, so the gate admits the handoff beside it.
#[test]
fn a_handoff_of_an_owner_that_its_standby_nominates_is_refused_owner_not_serving() {
    for stands in [true, false] {
        let mut zone = Zone::new();
        zone.open(100);
        zone.rebuild(Vec::new());
        zone.step();
        let outlived = zone.fixture.zone.bounds.silent_us() + 1;
        let age_us = if stands { FRESH_US } else { Some(outlived) };
        zone.nominates = Some((zone.record().attempts, age_us));
        zone.fixture.zone.phased(zone.handoff(7)).unwrap();
        zone.step();
        let decisions = &zone.fixture.zone.deployed().unwrap().decisions;
        let decided = match stands {
            true => *decisions == [Decision::Refused(Reason::OwnerNotServing)],
            false => matches!(decisions[..], [Decision::Admitted(_)]),
        };
        assert!(decided, "stands {stands}: {decisions:?}");
    }
}

#[test]
fn a_named_standby_without_an_enrolled_pair_admits_no_handoff_until_its_pair_enrolls() {
    let mut zone = Zone::built(false, |_| {});
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let survey = zone.step();
    assert!(
        !survey.plan().shards[0].protected,
        "{:?}",
        survey.plan().shards[0]
    );
    let refused = zone.fixture.zone.deployed().unwrap();
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Enrolling)]);
    assert_eq!(zone.requests().len(), 0);
    enroll_standbys(&mut zone.fixture);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let admitted = zone.fixture.zone.deployed().unwrap();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    zone.step();
    assert_eq!(zone.requests().len(), 1);
}

/// One tick of `cell`'s loop over the reports of [`surveyed_over`].
fn turn_over(cell: &mut Actuated, exit: Option<(u32, Exit)>) -> Survey {
    let survey = surveyed_over(cell, exit);
    acted(cell, survey)
}

/// One tick of `cell`'s loop over the reports of [`surveyed_as`].
fn turn_as(cell: &mut Actuated, edit: impl Fn(&mut VolumeEntry)) -> Survey {
    let survey = surveyed_as(cell, edit);
    acted(cell, survey)
}

/// Shard `number` moves to its named standby as a committed transfer moves it. The takeover write stands in for the
/// transfer's: it leaves the same owner, attempts and standby, and it asks neither a named checkpoint nor room for a
/// second attempt. The target then bumps the record as its own restart does.
fn move_to_standby(cell: &Actuated, number: u32) {
    super::actuate::take_over(cell, number);
    let mut client = super::actuate::owner(cell.store());
    let key = Key::Shard(super::actuate::shard(number));
    let read = client.read::<ShardRecord>(key).unwrap();
    client.bump(&read).unwrap();
}

/// A transfer's target reports how it took the shard: by its own restart, completed through the lineage arm at its
/// bump.
fn lineage(owned: &mut VolumeEntry) {
    owned.recovery = Recovery {
        kind: Some(RecoveryKind::Lineage),
        outcome: Some(RecoveryOutcome::Completed),
        ..Recovery::UNAVAILABLE
    };
    owned.ended = Some(crate::failover::report::Ended::RoleChanged);
}

/// The rest of a tick after its survey: the loop actuates the plan, the listed pairs enroll and one tick period
/// passes.
fn acted(cell: &mut Actuated, survey: Survey) -> Survey {
    cell.actuate(&survey);
    cell.enroll_listed();
    cell.now_us += 10 * S;
    survey
}

/// A survey of `cell`'s loop over the reports of [`surveyed_over`], with `exit` on the owner entry of shard 1.
fn surveyed_with(cell: &mut Actuated, exit: Option<Exit>) -> Survey {
    surveyed_over(cell, exit.map(|exit| (1, exit)))
}

/// A survey of `cell`'s loop over the reports of [`surveyed_as`], with the exit `exit.1` on the owner entry of shard
/// `exit.0`.
fn surveyed_over(cell: &mut Actuated, exit: Option<(u32, Exit)>) -> Survey {
    surveyed_as(cell, |owned| {
        let exit = exit.filter(|(exiting, _)| *exiting == owned.shard.get());
        owned.exit = exit.map(|(_, exit)| exit);
    })
}

/// A survey of `cell`'s loop over reports that follow the shard records: each host that is not silent reports a
/// serving entry at the record's tenure for each shard it owns, a standby entry for each shard that names it
/// standby, and no other entry. Each owner entry passes through `edit` before its host publishes it.
pub(super) fn surveyed_as(cell: &mut Actuated, edit: impl Fn(&mut VolumeEntry)) -> Survey {
    surveyed_keeping(cell, |owned| {
        edit(owned);
        true
    })
}

fn surveyed_keeping(cell: &mut Actuated, keep: impl Fn(&mut VolumeEntry) -> bool) -> Survey {
    surveyed_waiting(cell, keep, |_, _| true)
}

/// A host publishes its standby entry only if `waits(host_number, shard)` returns true.
fn surveyed_waiting(
    cell: &mut Actuated,
    keep: impl Fn(&mut VolumeEntry) -> bool,
    waits: impl Fn(u64, u32) -> bool,
) -> Survey {
    publish_waiting(cell, keep, waits);
    let directory = Ok(cell.fixture.directory());
    (cell.zone).survey(directory, &mut cell.fixture.world, cell.now_us)
}

/// The publications that [`surveyed_waiting`] reads.
fn publish_waiting(
    cell: &mut Actuated,
    keep: impl Fn(&mut VolumeEntry) -> bool,
    waits: impl Fn(u64, u32) -> bool,
) {
    let records: Vec<ShardRecord> = (1..=cell.fixture.shards)
        .map(|number| cell.shard(number))
        .collect();
    for number in 1..=cell.fixture.hosts {
        if cell.silent.contains(&number) {
            continue;
        }
        let mut entries = Vec::new();
        for record in &records {
            let (name, shard) = (record.active, record.shard.get());
            if record.owner == host(number) {
                let mut owned = VolumeEntry {
                    serving: Some(Serving::Serving),
                    served: Some(5),
                    read_defects: Some(0),
                    metadata: Some(crate::failover::report::Metadata::Open),
                    retention: crate::failover::rollout::tests::kept(),
                    ..entry(
                        name.as_str(),
                        shard,
                        record.generation.get(),
                        record.attempts,
                    )
                };
                if keep(&mut owned) {
                    entries.push(owned);
                }
            } else if record.standby == Some(host(number)) && waits(number, shard) {
                entries.push(VolumeEntry {
                    shard: record.shard,
                    named: Some(true),
                    phase: Some(Phase::Standby),
                    ..bare(name.as_str(), RecordedRole::Standby)
                });
            }
        }
        cell.fixture.publish(number, &entries);
    }
}

/// APART at the loop's survey: the plan a survey returns holds no designation of a host in flight for a shard whose
/// owner host is in flight too. The loop plans the designation of a host an unreleased row keeps in flight while the
/// owner's report shows no exit, leaves it out of each survey that reads the owner's exit in progress, and plans it
/// again once that exit reads exited or resumed. The loop reads an exit in progress at every other status: from its
/// receipt to its wait for a successor, and while it restarts for any reason.
#[test]
fn a_survey_plans_no_designation_that_pairs_a_host_in_flight_with_an_owner_in_flight() {
    let mut cell = Actuated::new(6, 1);
    let gate = StandbyGate::qualified();
    let opened = cell.zone.open_served(&gate, gate_bounds(), deadline(), 100);
    assert_eq!(opened, Ok(()));
    assert_eq!(
        cell.zone
            .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us),
        Some(Ok(()))
    );
    let planned = cell.planned(|step| matches!(step, Step::Designate { .. }));
    let record = cell.shard(1);
    let named = (planned.plan().steps.iter())
        .find_map(|step| match *step {
            Step::Designate { host, .. } => Some(host),
            _ => None,
        })
        .expect("a planned designation");
    assert_ne!(named, record.owner);
    let row = crate::failover::rollout::Action {
        id: ExitOperation::new([8; 16]).unwrap(),
        host: named,
        shard: (record.shard, record.generation, record.attempts),
        volume: record.active,
        kind: crate::failover::rollout::ActionKind::Transfer {
            target: record.owner,
        },
        seen: Some(([1; 16], 1)),
        admitted_us: cell.now_us,
        retry: 0,
        saved: record.checkpoint.is_some(),
    };
    assert_eq!(
        cell.zone
            .rebuild_deploy(vec![row], Vec::new(), None, cell.now_us),
        Some(Ok(()))
    );
    let designated = |survey: &Survey| {
        let designates =
            |step: &Step| matches!(*step, Step::Designate { host, .. } if host == named);
        survey.plan().steps.iter().any(designates)
    };
    let exit = |status| {
        let operation = ExitOperation::new([9; 16]).unwrap();
        Some(Exit { operation, status })
    };
    let alone = surveyed_with(&mut cell, None);
    assert!(designated(&alone), "{:?}", alone.plan().steps);
    let in_progress = [
        ExitStatus::Received,
        ExitStatus::Draining,
        ExitStatus::Withdrawn,
        ExitStatus::Waiting,
        ExitStatus::Restarting(Restart::Deadline),
        ExitStatus::Restarting(Restart::Refused(Stale::Target)),
        ExitStatus::Restarting(Restart::Refused(Stale::Volume)),
        ExitStatus::Restarting(Restart::Planned),
        ExitStatus::Restarting(Restart::TransferRefused),
        ExitStatus::Restarting(Restart::TransferUnknown),
    ];
    for status in in_progress {
        let paired = surveyed_with(&mut cell, exit(status));
        assert!(
            !designated(&paired),
            "{status:?}: {:?}",
            paired.plan().steps
        );
    }
    let ended = [
        ExitStatus::Exited,
        ExitStatus::Resumed(Resume::Deadline),
        ExitStatus::Resumed(Resume::Cut),
        ExitStatus::Resumed(Resume::Standby),
        ExitStatus::Resumed(Resume::Store),
    ];
    for status in ended {
        let free = surveyed_with(&mut cell, exit(status));
        assert!(designated(&free), "{status:?}: {:?}", free.plan().steps);
    }
    let moved = vec![(record.owner, MoveId::new([7; 16]))];
    let restored = cell
        .zone
        .rebuild_deploy(vec![row], moved, None, cell.now_us);
    assert_eq!(restored, Some(Ok(())));
    let beside_the_move = surveyed_with(&mut cell, None);
    assert!(
        !designated(&beside_the_move),
        "{:?}",
        beside_the_move.plan().steps
    );
}

#[test]
fn a_survey_plans_no_designation_of_a_host_under_a_move() {
    let mut cell = Actuated::new(6, 1);
    let gate = StandbyGate::qualified();
    let opened = cell.zone.open_served(&gate, gate_bounds(), deadline(), 100);
    assert_eq!(opened, Ok(()));
    assert_eq!(
        cell.zone
            .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us),
        Some(Ok(()))
    );
    let planned = cell.planned(|step| matches!(step, Step::Designate { .. }));
    let named = (planned.plan().steps.iter())
        .find_map(|step| match *step {
            Step::Designate { host, .. } => Some(host),
            _ => None,
        })
        .expect("a planned designation");
    assert_ne!(named, cell.shard(1).owner);
    let designated = |survey: &Survey| {
        let designates =
            |step: &Step| matches!(*step, Step::Designate { host, .. } if host == named);
        survey.plan().steps.iter().any(designates)
    };
    let draining = || {
        let operation = ExitOperation::new([9; 16]).unwrap();
        let status = ExitStatus::Draining;
        Some(Exit { operation, status })
    };
    let decided = |cell: &mut Actuated, command: Command| {
        assert_eq!(cell.zone.phased(command), Ok(()));
        let mut survey = surveyed_with(cell, None);
        survey.edit().plan.steps.clear();
        cell.actuate(&survey);
        cell.now_us += 10 * S;
        cell.zone.deployed().unwrap().decisions.clone()
    };
    let beside_the_exit = surveyed_with(&mut cell, draining());
    assert!(
        designated(&beside_the_exit),
        "{:?}",
        beside_the_exit.plan().steps
    );
    let id = MoveId::new([7; 16]);
    let restored = cell
        .zone
        .rebuild_deploy(Vec::new(), vec![(named, id)], None, cell.now_us);
    assert_eq!(restored, Some(Ok(())));
    let moves: Vec<_> = (cell.zone.gate().unwrap().host_moves())
        .map(|held| (held.host, held.id))
        .collect();
    assert_eq!(moves, [(named, id)]);
    let at_rest = surveyed_with(&mut cell, None);
    assert!(!designated(&at_rest), "{:?}", at_rest.plan().steps);
    let blocker = state_of(at_rest.plan(), 1).1;
    assert_eq!(blocker, Some(Blocker::NoEligibleHost));
    let paired = surveyed_with(&mut cell, draining());
    assert!(!designated(&paired), "{:?}", paired.plan().steps);
    let ended = decided(&mut cell, Command::HostMoved { host: named, id });
    assert_eq!(ended, [Decision::Accepted]);
    let free = surveyed_with(&mut cell, draining());
    assert!(designated(&free), "{:?}", free.plan().steps);
}

/// The survey hands its plan the hosts of the open phase's standing moves: with the host a survey reserves as the
/// shard's new standby under a move, the next survey reserves another host.
#[test]
fn a_survey_reserves_no_host_under_a_move_as_a_shard_s_new_standby() {
    let mut cell = Actuated::new(6, 1);
    let first = cell.planned(|step| matches!(step, Step::Reserve { .. }));
    let chosen = reserved(&first).unwrap();
    let gate = StandbyGate::qualified();
    let opened = cell.zone.open_served(&gate, gate_bounds(), deadline(), 100);
    assert_eq!(opened, Ok(()));
    let moves = vec![(chosen, MoveId::new([7; 16]))];
    let restored = cell
        .zone
        .rebuild_deploy(Vec::new(), moves, None, cell.now_us);
    assert_eq!(restored, Some(Ok(())));
    let beside = cell.survey();
    let other = reserved(&beside);
    assert!(
        other.is_some_and(|other| other != chosen),
        "{:?}",
        beside.plan().steps
    );
}

#[test]
fn a_survey_gives_no_new_role_before_the_rebuild_and_a_rebuild_supersedes_the_survey_ahead_of_it() {
    use crate::failover::zone_loop::actuate::Discard;
    let mut cell = Actuated::new(6, 1);
    let first = cell.planned(|step| matches!(step, Step::Reserve { .. }));
    let chosen = reserved(&first).unwrap();
    let gate = StandbyGate::qualified();
    let opened = cell.zone.open_served(&gate, gate_bounds(), deadline(), 100);
    assert_eq!(opened, Ok(()));
    let unknown = cell.survey();
    assert_eq!(unknown.plan().steps, [], "{:?}", unknown.plan().steps);
    let unplaced = (ShardState::NoCandidate, Some(Blocker::NoEligibleHost));
    assert_eq!(state_of(unknown.plan(), 1), unplaced);
    let rebuilt = cell
        .zone
        .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    let planned = cell.survey();
    assert_eq!(reserved(&planned), Some(chosen));
    let moves = vec![(chosen, MoveId::new([7; 16]))];
    let restored = cell
        .zone
        .rebuild_deploy(Vec::new(), moves, None, cell.now_us);
    assert_eq!(restored, Some(Ok(())));
    let world = &mut cell.fixture.world;
    let stale = cell.zone.actuate(&gate, &planned, cell.now_us, world);
    assert_eq!(stale.err(), Some(Discard::Superseded));
    let beside = cell.survey();
    let other = reserved(&beside);
    assert!(other.is_some_and(|other| other != chosen), "{other:?}");
    let twice = vec![
        (chosen, MoveId::new([7; 16])),
        (chosen, MoveId::new([8; 16])),
    ];
    let refused = cell
        .zone
        .rebuild_deploy(Vec::new(), twice, None, cell.now_us);
    let conflict = crate::failover::rollout::RebuildError::Move(chosen);
    assert_eq!(refused, Some(Err(conflict)));
    let world = &mut cell.fixture.world;
    let behind = cell.zone.actuate(&gate, &beside, cell.now_us, world);
    assert_eq!(behind.err(), Some(Discard::Superseded));
    let unrebuilt = cell.survey();
    assert_eq!(reserved(&unrebuilt), None);
    let moves = vec![(chosen, MoveId::new([7; 16]))];
    let again = cell
        .zone
        .rebuild_deploy(Vec::new(), moves, None, cell.now_us);
    assert_eq!(again, Some(Ok(())));
    let rebuilt = cell.survey();
    let other = reserved(&rebuilt);
    assert!(other.is_some_and(|other| other != chosen), "{other:?}");
    let reopened = cell
        .zone
        .open_deploy(&gate, gate_bounds(), deadline(), 200, Predecessor::Read);
    assert_eq!(reopened, Ok(()));
    let world = &mut cell.fixture.world;
    let earlier = cell.zone.actuate(&gate, &rebuilt, cell.now_us, world);
    assert_eq!(earlier.err(), Some(Discard::Superseded));
    assert_eq!(reserved(&cell.survey()), None);
}

/// The host a survey reserves as shard 1's new standby.
fn reserved(survey: &Survey) -> Option<crate::failover::records::Host> {
    (survey.plan().steps.iter()).find_map(|step| match *step {
        Step::Reserve { host, .. } => Some(host),
        _ => None,
    })
}

type Effects = (
    Vec<(ShardRecord, VolumeRecord)>,
    Option<crate::failover::standbys::Census>,
    [usize; 3],
);

fn effects(cell: &Actuated) -> Effects {
    let now = cell.snapshot();
    let world = &cell.fixture.world;
    let requests = [
        world.events().len(),
        world.provider.calls,
        world.provider.reads,
    ];
    (now.shards, now.census, requests)
}

fn held_ticks(cell: &mut Actuated, readings: &[Row]) {
    assert!(!readings.is_empty(), "one tick or more");
    for (tick, &expected) in readings.iter().enumerate() {
        let survey = cell.survey();
        assert_eq!(survey.plan().steps, [], "tick {tick}");
        assert_eq!(state_of(survey.plan(), 1), expected, "tick {tick}");
        cell.actuate(&survey);
        cell.now_us += 10 * S;
    }
}

/// `from_start` supplies shard 1's expected readings for the first `ticks` surveys of a new loop. The first survey
/// reads the owner short of live, so shard 1 reads `OwnerUnknown` with `OwnerNotReady`; each later survey reads
/// `then`.
fn from_start(ticks: usize, then: Row) -> Vec<Row> {
    assert!(ticks > 0, "one tick or more");
    let first = (ShardState::OwnerUnknown, Some(Blocker::OwnerNotReady));
    let mut readings = vec![then; ticks];
    readings[0] = first;
    readings
}

/// SERVED, for a new standby. The controller's record holds one standing move, of the host a loop under
/// `Controller::Absent` reserves as shard 1's standby. A loop under `Controller::Serves` plans no step on every
/// tick from its start, through the controller's open, until the rebuild restores the move. Its first survey reads
/// the owner short of live and the shard `OwnerUnknown` with `OwnerNotReady`. From the second survey through the
/// rebuild, shard 1 reads `NoCandidate` with `NoEligibleHost`. The first survey after the rebuild reserves another
/// host. A successor loop in a new process repeats the wait from its own first survey.
#[test]
fn a_served_loop_gives_no_host_a_role_until_its_controller_s_open_phase_has_rebuilt() {
    use crate::failover::zone_loop::actuate::Discard;
    let mut unserved = Actuated::new(6, 1);
    let start_us = unserved.now_us;
    let enrolling = unserved.planned(|step| matches!(step, Step::Reserve { .. }));
    let moved = reserved(&enrolling).unwrap();
    let warm = ((unserved.now_us - start_us) / (10 * S)) as usize + 2;
    let moves = || vec![(moved, MoveId::new([7; 16]))];
    let unplaced = (ShardState::NoCandidate, Some(Blocker::NoEligibleHost));
    let gate = StandbyGate::qualified();

    let served = super::config::bounds().served();
    let mut cell = Actuated::with(6, 1, true, served);
    held_ticks(&mut cell, &from_start(warm, unplaced));
    assert!(cell.zone.gate().is_none());
    let closed = cell.survey();
    assert_eq!(closed.plan().steps, []);
    assert_eq!(state_of(closed.plan(), 1), unplaced);
    let unopened = cell
        .zone
        .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(unopened, None);
    let opened = cell
        .zone
        .open_deploy(&gate, gate_bounds(), deadline(), 100, Predecessor::Read);
    assert_eq!(opened, Ok(()));
    cell.actuate(&closed);
    cell.now_us += 10 * S;
    held_ticks(&mut cell, &[unplaced; 2]);
    let unrebuilt = cell.survey();
    assert_eq!(unrebuilt.plan().steps, []);
    assert_eq!(state_of(unrebuilt.plan(), 1), unplaced);
    let restored = cell
        .zone
        .rebuild_deploy(Vec::new(), moves(), None, cell.now_us);
    assert_eq!(restored, Some(Ok(())));
    let world = &mut cell.fixture.world;
    let stale = cell.zone.actuate(&gate, &unrebuilt, cell.now_us, world);
    assert_eq!(stale.err(), Some(Discard::Superseded));
    let beside = reserved(&cell.survey());
    assert!(beside.is_some_and(|host| host != moved), "{beside:?}");

    cell.restart();
    held_ticks(&mut cell, &from_start(warm, unplaced));
    assert!(cell.zone.gate().is_none());
    let opened = cell
        .zone
        .open_deploy(&gate, gate_bounds(), deadline(), 200, Predecessor::Read);
    assert_eq!(opened, Ok(()));
    held_ticks(&mut cell, &[unplaced; 2]);
    let restored = cell
        .zone
        .rebuild_deploy(Vec::new(), moves(), None, cell.now_us);
    assert_eq!(restored, Some(Ok(())));
    let beside = reserved(&cell.survey());
    assert!(beside.is_some_and(|host| host != moved), "{beside:?}");
}

/// SERVED, for a loop under `Controller::Absent`. While no `open_deploy` has reached the loop it reads the known
/// empty set of moves and plans shard 1's reservation. `open_deploy` refuses `Unserved` ahead of its other checks
/// and leaves the phase closed, so a command reads `Closed`, a rebuild reads no phase and the status carries no
/// gate. From the refusal the loop reads every host as under a move: `actuate` discards the survey taken ahead of the
/// refusal `Superseded`, each later survey plans no step and reads the shard `NoCandidate` with `NoEligibleHost`,
/// and the stored records and census stand as they stood at the refusal.
#[test]
fn a_loop_no_controller_serves_refuses_the_open_and_gives_no_host_a_role_from_the_refusal() {
    use crate::failover::zone_loop::actuate::Discard;
    let short = Bounds::new(1, 1, 10 * S, 30 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    for bounds in [gate_bounds(), short] {
        let mut cell = Actuated::new(6, 1);
        let start_us = cell.now_us;
        let ended = || Command::HostMoved {
            host: host(1),
            id: MoveId::new([7; 16]),
        };
        assert_eq!(cell.zone.command(ended()), Err(CommandRefusal::Closed));
        let unopened = cell
            .zone
            .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
        assert_eq!(unopened, None);
        let enrolling = cell.planned(|step| matches!(step, Step::Reserve { .. }));
        assert!(reserved(&enrolling).is_some());
        assert_eq!(gate_pair(&enrolling), None);
        let warm = ((cell.now_us - start_us) / (10 * S)) as usize + 2;
        let gate = StandbyGate::qualified();
        let opened = cell
            .zone
            .open_deploy(&gate, bounds, deadline(), 100, Predecessor::Read);
        assert_eq!(opened, Err(OpenRefusal::Unserved));
        assert!(cell.zone.gate().is_none());
        assert_eq!(cell.zone.command(ended()), Err(CommandRefusal::Closed));
        let rebuilt = cell
            .zone
            .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
        assert_eq!(rebuilt, None);
        let stored = |cell: &Actuated| {
            let now = cell.snapshot();
            (now.shards, now.census)
        };
        let refused = stored(&cell);
        let world = &mut cell.fixture.world;
        let stale = cell.zone.actuate(&gate, &enrolling, cell.now_us, world);
        assert_eq!(stale.err(), Some(Discard::Superseded));
        let unplaced = (ShardState::NoCandidate, Some(Blocker::NoEligibleHost));
        held_ticks(&mut cell, &vec![unplaced; warm]);
        let last = cell.survey();
        assert_eq!(last.plan().steps, []);
        assert_eq!(state_of(last.plan(), 1), unplaced);
        assert_eq!(gate_pair(&last), None);
        assert_eq!(stored(&cell), refused);
    }
}

#[test]
fn actuate_refuses_a_survey_that_an_earlier_loop_took_under_another_reading_of_the_moves() {
    use crate::failover::zone_loop::actuate::Discard;
    let mut cell = Actuated::new(6, 1);
    let kept = cell.planned(|step| matches!(step, Step::Reserve { .. }));
    cell.restart();
    let gate = StandbyGate::qualified();
    let opened = cell
        .zone
        .open_deploy(&gate, gate_bounds(), deadline(), 100, Predecessor::Read);
    assert_eq!(opened, Err(OpenRefusal::Unserved));
    let mut latest = cell.survey();
    while latest.status().tick < kept.status().tick {
        latest = cell.survey();
    }
    assert_eq!(latest.status().tick, kept.status().tick);
    assert_eq!(latest.plan().steps, []);
    let stored = |cell: &Actuated| {
        let now = cell.snapshot();
        (now.shards, now.census)
    };
    let before = stored(&cell);
    let world = &mut cell.fixture.world;
    let foreign = cell.zone.actuate(&gate, &kept, cell.now_us, world);
    assert_eq!(foreign.err(), Some(Discard::Superseded));
    assert_eq!(stored(&cell), before);
}

#[test]
fn actuate_refuses_a_survey_of_an_earlier_loop_at_the_same_tick_number_and_reading_of_the_moves() {
    use crate::failover::zone_loop::actuate::Discard;
    let mut cell = Actuated::new(6, 1);
    let kept = cell.planned(|step| matches!(step, Step::Reserve { .. }));
    cell.restart();
    let gate = StandbyGate::qualified();
    let mut latest = cell.survey();
    while latest.status().tick < kept.status().tick {
        latest = cell.survey();
    }
    assert_eq!(latest.status().tick, kept.status().tick);
    let stored = |cell: &Actuated| {
        let now = cell.snapshot();
        (now.shards, now.census)
    };
    let before = stored(&cell);
    let world = &mut cell.fixture.world;
    let foreign = cell.zone.actuate(&gate, &kept, cell.now_us, world);
    assert_eq!(foreign.err(), Some(Discard::Superseded));
    assert_eq!(stored(&cell), before);
    let world = &mut cell.fixture.world;
    let own = cell
        .zone
        .actuate(&gate, &latest.clone(), cell.now_us, world);
    assert!(own.is_ok(), "{:?}", own.err());
}

/// The reading of the moves `survey` and `cell`'s loop share, where the survey's tick number is the loop's
/// latest as well: the two things beside the identity that `ZoneLoop::admits` compares.
fn same_tick_and_moves(cell: &Actuated, survey: &Survey) -> Option<Moves> {
    let (tick, ..) = cell.zone.survey.times()?;
    let moves = cell.zone.moving();
    (survey.status().tick == tick && *survey.moves() == moves).then_some(moves)
}

/// TICK-ORDER, for a reopen. A served loop reads every host as under a move while its open phase's gate has not
/// rebuilt, and reads the same behind a reopen of that phase, so the reading of the moves tells a survey of the
/// earlier gate from one of the new gate in no way. A reopen the loop refuses, `Stale` or `RetryWindow`, and a
/// rebuild that fails leave the
/// gate as it stood, and `actuate` admits the survey taken ahead of them. The reopen the loop accepts withdraws the
/// identity of the survey taken ahead of it, which plans no step: with its tick number and its reading of the
/// moves equal to the loop's, `actuate` refuses that survey `Superseded` before the deploy phase runs, so the new
/// gate holds no outcome, and `actuate` admits the survey the loop issues behind the reopen.
#[test]
fn actuate_refuses_a_survey_taken_before_a_reopen_of_the_deploy_phase() {
    use crate::failover::zone_loop::actuate::Discard;
    let served = super::config::bounds().served();
    let mut cell = Actuated::with(6, 1, true, served);
    let gate = StandbyGate::qualified();
    let opened = cell
        .zone
        .open_deploy(&gate, gate_bounds(), deadline(), 100, Predecessor::Read);
    assert_eq!(opened, Ok(()));
    let unplaced = (ShardState::NoCandidate, Some(Blocker::NoEligibleHost));
    held_ticks(&mut cell, &from_start(2, unplaced));

    let standing = cell.survey();
    let stale = cell
        .zone
        .open_deploy(&gate, gate_bounds(), deadline(), 100, Predecessor::Read);
    assert_eq!(stale, Err(OpenRefusal::Stale));
    let short = Bounds::new(1, 1, 10 * S, 30 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let unfit = cell
        .zone
        .open_deploy(&gate, short, deadline(), 200, Predecessor::Read);
    assert_eq!(unfit, Err(OpenRefusal::RetryWindow));
    let twice = vec![
        (host(1), MoveId::new([7; 16])),
        (host(1), MoveId::new([8; 16])),
    ];
    let failed = cell
        .zone
        .rebuild_deploy(Vec::new(), twice, None, cell.now_us);
    let conflict = crate::failover::rollout::RebuildError::Move(host(1));
    assert_eq!(failed, Some(Err(conflict)));
    let world = &mut cell.fixture.world;
    let admitted = cell.zone.actuate(&gate, &standing, cell.now_us, world);
    assert_eq!(admitted.err(), None);
    cell.now_us += 10 * S;

    let earlier = cell.survey();
    assert_eq!(earlier.plan().steps, []);
    let reopened = cell
        .zone
        .open_deploy(&gate, gate_bounds(), deadline(), 200, Predecessor::Read);
    assert_eq!(reopened, Ok(()));
    assert_eq!(same_tick_and_moves(&cell, &earlier), Some(Moves::Unknown));
    let world = &mut cell.fixture.world;
    let refused = cell.zone.actuate(&gate, &earlier, cell.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    assert_eq!(
        cell.zone.deployed(),
        None,
        "the refused call ran no deploy phase on the reopened gate"
    );
    let own = cell.survey();
    let world = &mut cell.fixture.world;
    let admitted = cell.zone.actuate(&gate, &own, cell.now_us, world);
    assert_eq!(admitted.err(), None);
    assert!(cell.zone.deployed().is_some());
}

/// TICK-ORDER requires `actuate` to reject a pre-rebuild survey as `Superseded` after `rebuild_deploy` succeeds.
/// The first rebuild repeats an empty log with no move.
/// The second rebuild restores the unreleased transfer row.
/// The restored transfer causes the next survey to withhold its shard's reservation (TRANSFER-HOLDS-RECORDS).
/// Each pre-rebuild survey matches the loop's tick number and move set, isolating survey identity as the
/// expected reason for `Superseded`.
#[test]
fn actuate_refuses_a_survey_taken_before_a_successful_rebuild_of_the_gate() {
    use crate::failover::zone_loop::actuate::Discard;
    let mut cell = Actuated::new(6, 1);
    let gate = StandbyGate::qualified();
    let opened = cell.zone.open_served(&gate, gate_bounds(), deadline(), 100);
    assert_eq!(opened, Ok(()));
    let empty = cell
        .zone
        .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(empty, Some(Ok(())));
    let unchanged = cell.planned(|step| matches!(step, Step::Reserve { .. }));
    let again = cell
        .zone
        .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(again, Some(Ok(())));
    assert_eq!(same_tick_and_moves(&cell, &unchanged), Some(Moves::NONE));
    let world = &mut cell.fixture.world;
    let refused = cell.zone.actuate(&gate, &unchanged, cell.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));

    let mut cell = shared_candidate();
    cell.zone.command(handoff_of(&cell, 2)).unwrap();
    turn_over(&mut cell, None);
    let admitted = cell.zone.deployed().unwrap().clone();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    let deploy = cell.zone.deploy.as_ref().unwrap();
    let rows: Vec<_> = deploy.gate().unreleased().copied().collect();
    let [row] = rows[..] else {
        panic!("{rows:?}");
    };
    let record = cell.shard(2);
    let target = record.standby.unwrap();
    assert_eq!(
        (row.host, row.shard, row.kind),
        (
            record.owner,
            (record.shard, record.generation, record.attempts),
            crate::failover::rollout::ActionKind::Transfer { target }
        )
    );
    cell.lose(target.get());
    let bounds = Bounds::new(2, 2, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let reopened = cell
        .zone
        .open_deploy(&gate, bounds, deadline(), 200, Predecessor::Read);
    assert_eq!(reopened, Ok(()));
    let short = cell
        .zone
        .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(short, Some(Ok(())));
    let reserves = |survey: &Survey| {
        let second = |step: &Step| matches!(step, Step::Reserve { shard, .. } if shard.get() == 2);
        survey.plan().steps.iter().any(second)
    };
    let mut planned = surveyed_over(&mut cell, None);
    for _ in 0..12 {
        if reserves(&planned) {
            break;
        }
        acted(&mut cell, planned);
        planned = surveyed_over(&mut cell, None);
    }
    assert!(reserves(&planned), "{:?}", planned.plan().steps);
    let restored = cell
        .zone
        .rebuild_deploy(vec![row], Vec::new(), None, cell.now_us);
    assert_eq!(restored, Some(Ok(())));
    let stored = |cell: &Actuated| {
        let now = cell.snapshot();
        (now.shards, now.census)
    };
    let before = stored(&cell);
    assert_eq!(same_tick_and_moves(&cell, &planned), Some(Moves::NONE));
    let world = &mut cell.fixture.world;
    let refused = cell.zone.actuate(&gate, &planned, cell.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    assert_eq!(stored(&cell), before);
    let unanswered = surveyed_over(&mut cell, None);
    assert!(
        reserves(&unanswered),
        "a restored transfer whose owner reports no exit leaves its lost target's shard to the plan"
    );
    let exiting = Exit {
        operation: row.id,
        status: ExitStatus::Received,
    };
    let held = surveyed_over(&mut cell, Some((2, exiting)));
    assert!(!reserves(&held), "{:?}", held.plan().steps);
    let world = &mut cell.fixture.world;
    let admitted = cell.zone.actuate(&gate, &held, cell.now_us, world);
    assert_eq!(admitted.err(), None);
    assert_eq!(stored(&cell), before);
}

/// TICK-ORDER, for a directory the loop admits behind a survey. A survey plans shard 1's reservation, which needs a
/// new attach. A standalone `observe` then admits a later directory that enables the operator's hold (HOLDS in
/// `zone_loop::plan`) and keeps every other field. `ZoneLoop::observe` withdraws the survey's
/// identity. `actuate` then returns `Superseded` for that survey and
/// preserves the effects, stored records and census; the next survey reads the hold and skips shard 1's
/// reservation, and `actuate` admits the next survey.
#[test]
fn actuate_refuses_a_survey_taken_before_the_loop_admitted_the_operator_s_hold() {
    use crate::failover::zone_loop::actuate::Discard;
    let mut cell = Actuated::new(6, 1);
    let planned = cell.planned(|step| matches!(step, Step::Reserve { .. }));
    assert!(!planned.plan().holds.operator);
    let mut held = cell.fixture.listing.clone().unwrap();
    held.version += 1;
    held.zone_hold = true;
    cell.fixture.listing = Some(held);
    let later = Ok(cell.fixture.directory());
    let observed = (cell.zone).observe(later, &mut cell.fixture.world, cell.now_us);
    assert!(observed.zone.as_ref().unwrap().directory.zone_hold());
    let before = effects(&cell);
    assert_eq!(same_tick_and_moves(&cell, &planned), Some(Moves::NONE));
    let gate = StandbyGate::qualified();
    let world = &mut cell.fixture.world;
    let refused = cell.zone.actuate(&gate, &planned, cell.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    assert_eq!(effects(&cell), before);
    let stored = |cell: &Actuated| {
        let now = cell.snapshot();
        (now.shards, now.census)
    };
    let before = stored(&cell);
    let under_hold = cell.survey();
    assert!(under_hold.plan().holds.operator);
    assert_eq!(reserved(&under_hold), None, "{:?}", under_hold.plan().steps);
    let world = &mut cell.fixture.world;
    let admitted = cell.zone.actuate(&gate, &under_hold, cell.now_us, world);
    assert_eq!(admitted.err(), None);
    assert_eq!(stored(&cell), before);
}

/// TICK-ORDER: `ZoneLoop::observe` revokes the latest survey identity on entry, even when the tick stays unchanged.
/// `actuate` refuses a survey taken before the loop admitted a later directory.
#[test]
fn actuate_refuses_a_survey_taken_before_the_loop_admitted_a_later_directory() {
    use crate::failover::zone_loop::actuate::Discard;
    use crate::failover::zone_loop::directory::HostEntry;
    type Change = fn(&mut Listing, usize, usize);
    let changes: [(&str, Change, bool); 6] = [
        (
            "drained",
            |listing, chosen, _| listing.hosts[chosen].state = DirectoryState::Draining,
            true,
        ),
        (
            "retired",
            |listing, chosen, _| listing.hosts[chosen].state = DirectoryState::Retired,
            true,
        ),
        (
            "owner placed beside the reserved host",
            |listing, chosen, owner| {
                listing.hosts[owner].placement.partition =
                    listing.hosts[chosen].placement.partition;
            },
            true,
        ),
        (
            "roles limit lowered",
            |listing, _, _| listing.host_roles_max -= 1,
            false,
        ),
        ("version alone", |_, _, _| {}, false),
        (
            "zone host added",
            |listing, _, _| listing.hosts.push(super::directory::entry(7, 1)),
            false,
        ),
    ];
    let gate = StandbyGate::qualified();
    let mut read = Vec::new();
    for (name, change, displaces) in changes {
        let mut cell = Actuated::new(6, 1);
        let planned = cell.planned(|step| matches!(step, Step::Reserve { .. }));
        let chosen = reserved(&planned).unwrap();
        let owner = cell.shard(1).owner;
        let mut listing = cell.fixture.listing.clone().unwrap();
        let held = listing.clone();
        let at = |host| {
            let found = |entry: &HostEntry| entry.host == host;
            held.hosts.iter().position(found).unwrap()
        };
        listing.version += 1;
        change(&mut listing, at(chosen), at(owner));
        let version = listing.version;
        cell.fixture.listing = Some(listing);
        let later = Ok(cell.fixture.directory());
        let observed = (cell.zone).observe(later, &mut cell.fixture.world, cell.now_us);
        let admitted = observed.zone.as_ref().unwrap().directory.version();
        assert_eq!(admitted, version, "{name}");
        let before = effects(&cell);
        assert_eq!(
            same_tick_and_moves(&cell, &planned),
            Some(Moves::NONE),
            "{name}"
        );
        let world = &mut cell.fixture.world;
        let refused = cell.zone.actuate(&gate, &planned, cell.now_us, world);
        let quiet = effects(&cell) == before;
        let next = cell.survey();
        let displaced = !displaces || reserved(&next) != Some(chosen);
        let world = &mut cell.fixture.world;
        let admitted = cell.zone.actuate(&gate, &next, cell.now_us, world);
        read.push((name, refused.err(), quiet, displaced, admitted.err()));
    }
    let refused = |name| (name, Some(Discard::Superseded), true, true, None);
    let expected = changes.map(|(name, ..)| refused(name));
    assert_eq!(read, expected);
}

/// TICK-ORDER: `observe` revokes the survey on entry when the source repeats the directory, returns no
/// directory, or returns a directory the loop rejects as a successor.
#[test]
fn actuate_refuses_a_survey_behind_an_observe_that_admits_no_later_directory() {
    use crate::failover::zone_loop::actuate::{Discard, Outcome, Verdict};
    use crate::failover::zone_loop::directory::{Directory, ReconcilerProjection};
    use crate::failover::zone_loop::sources::Unreachable;
    type Read = fn(&mut Actuated) -> Result<Directory<ReconcilerProjection>, Unreachable>;
    let reads: [(&str, Read, bool); 3] = [
        ("repeat", |cell| Ok(cell.fixture.directory()), true),
        ("unread", |_| Err(Unreachable), false),
        (
            "refused as no successor",
            |cell| {
                let listing = cell.fixture.listing.clone().unwrap();
                let mut held_on = listing.clone();
                held_on.zone_hold = true;
                cell.fixture.listing = Some(held_on);
                let same_version = cell.fixture.directory();
                cell.fixture.listing = Some(listing);
                Ok(same_version)
            },
            false,
        ),
    ];
    let gate = StandbyGate::qualified();
    let mut seen = Vec::new();
    for (name, read, viewed) in reads {
        let mut cell = Actuated::new(6, 1);
        let planned = cell.planned(|step| matches!(step, Step::Reserve { .. }));
        let directory = read(&mut cell);
        let observed = (cell.zone).observe(directory, &mut cell.fixture.world, cell.now_us);
        assert_eq!(observed.zone.is_ok(), viewed, "{name}");
        let before = effects(&cell);
        assert_eq!(
            same_tick_and_moves(&cell, &planned),
            Some(Moves::NONE),
            "{name}"
        );
        let world = &mut cell.fixture.world;
        let refused = cell.zone.actuate(&gate, &planned, cell.now_us, world);
        let quiet = effects(&cell) == before;
        let next = cell.survey();
        let chosen = reserved(&next);
        let world = &mut cell.fixture.world;
        let outcomes = cell.zone.actuate(&gate, &next, cell.now_us, world);
        let reservation = |outcome: &Outcome| {
            let reserve =
                matches!(outcome.step, Step::Reserve { host, .. } if Some(host) == chosen);
            reserve && outcome.verdict == Verdict::Advance
        };
        let advanced = outcomes.is_ok_and(|outcomes| outcomes.iter().any(reservation));
        seen.push((name, refused.err(), quiet, advanced));
    }
    let refused = |name| (name, Some(Discard::Superseded), true, true);
    let expected = reads.map(|(name, ..)| refused(name));
    assert_eq!(seen, expected);
}

/// TICK-ORDER: The later `observe` revokes the survey on entry, before reading `Unknown` for the host the
/// survey read as `Lost`.
#[test]
fn actuate_refuses_a_survey_that_read_a_host_lost_before_an_observe_read_it_otherwise() {
    use crate::failover::records::Host;
    use crate::failover::zone_loop::actuate::Discard;
    use crate::failover::zone_loop::evidence::HostEvidence;
    use crate::failover::zone_loop::observe::Observation;
    type Change = fn(&mut Actuated, Host);
    let changes: [(&str, Change); 2] = [
        ("report read unanswered", |cell, lost| {
            cell.fixture.world.faults.reports.insert(lost);
        }),
        ("instance listed running", |cell, lost| {
            let mut listed = cell.fixture.world.instances.iter_mut();
            let own = listed.find(|listed| listed.instance == instance(lost.get()));
            own.unwrap().state = InstanceState::Running;
        }),
    ];
    let gate = StandbyGate::qualified();
    let mut read = Vec::new();
    for (name, change) in changes {
        let mut cell = shared_candidate();
        let lost = cell.shard(2).standby.unwrap();
        cell.lose(lost.get());
        let reserves = |survey: &Survey| {
            let second =
                |step: &Step| matches!(step, Step::Reserve { shard, .. } if shard.get() == 2);
            survey.plan().steps.iter().any(second)
        };
        let mut planned = surveyed_over(&mut cell, None);
        for _ in 0..12 {
            if reserves(&planned) {
                break;
            }
            acted(&mut cell, planned);
            planned = surveyed_over(&mut cell, None);
        }
        assert!(reserves(&planned), "{name}: {:?}", planned.plan().steps);
        let verdict = |observation: &Observation| {
            let view = observation.zone.as_ref().unwrap();
            let found = view.hosts.iter().find(|view| view.entry.host == lost);
            found.unwrap().verdict
        };
        assert_eq!(verdict(planned.observation()), HostEvidence::Lost, "{name}");
        change(&mut cell, lost);
        let directory = Ok(cell.fixture.directory());
        let observed = (cell.zone).observe(directory, &mut cell.fixture.world, cell.now_us);
        let later = verdict(&observed);
        let before = effects(&cell);
        assert_eq!(
            same_tick_and_moves(&cell, &planned),
            Some(Moves::NONE),
            "{name}"
        );
        let world = &mut cell.fixture.world;
        let refused = cell.zone.actuate(&gate, &planned, cell.now_us, world);
        read.push((name, later, refused.err(), effects(&cell) == before));
    }
    let superseded = Some(Discard::Superseded);
    let expected = [
        (changes[0].0, HostEvidence::Unknown, superseded, true),
        (changes[1].0, HostEvidence::Unknown, superseded, true),
    ];
    assert_eq!(read, expected);
}

struct Unwinds<'a> {
    world: &'a mut super::world::World,
}

impl crate::failover::zone_loop::sources::ReportSource for Unwinds<'_> {
    fn latest(
        &mut self,
        hosts: &[crate::failover::records::Host],
    ) -> Vec<Result<Option<Vec<u8>>, crate::failover::zone_loop::sources::Unreachable>> {
        self.world.latest(hosts)
    }
}

impl crate::failover::zone_loop::sources::InstanceSource for Unwinds<'_> {
    fn instances(
        &mut self,
        zone: crate::failover::standbys::Zone,
    ) -> Result<
        Vec<crate::failover::zone_loop::evidence::Instance>,
        crate::failover::attachments::Unlisted,
    > {
        assert_ne!(zone, self.world.zone, "the source unwinds at this listing");
        self.world.instances(zone)
    }
}

impl crate::failover::zone_loop::sources::VolumeSource for Unwinds<'_> {
    fn volumes(
        &mut self,
        zone: crate::failover::standbys::Zone,
    ) -> Result<
        Vec<crate::failover::zone_loop::sources::ListedVolume>,
        crate::failover::attachments::Unlisted,
    > {
        self.world.volumes(zone)
    }
}

/// TICK-ORDER: `observe` revokes the survey on entry, so a source that unwinds at the instance listing, after the
/// report reads, leaves the survey revoked.
#[test]
fn actuate_refuses_a_survey_taken_before_an_observe_that_accepted_a_report_and_unwound() {
    use crate::failover::zone_loop::actuate::Discard;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Arc;
    let mut cell = Actuated::new(6, 1);
    let planned = cell.planned(|step| matches!(step, Step::Reserve { .. }));
    let view = planned.observation().zone.as_ref().unwrap();
    let first = view.hosts.iter().find(|view| view.entry.host == host(1));
    let earlier = first.unwrap().report.clone().unwrap();
    assert!(Arc::ptr_eq(
        cell.zone.reports.latest(host(1)).unwrap(),
        &earlier
    ));
    cell.fixture.publish(1, &[]);
    let directory = Ok(cell.fixture.directory());
    let now_us = cell.now_us;
    let mut sources = Unwinds {
        world: &mut cell.fixture.world,
    };
    let zone = &mut cell.zone;
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        zone.observe(directory, &mut sources, now_us);
    }));
    assert!(unwound.is_err());
    assert!(!Arc::ptr_eq(
        cell.zone.reports.latest(host(1)).unwrap(),
        &earlier
    ));
    let stored = |cell: &Actuated| {
        let now = cell.snapshot();
        (now.shards, now.census)
    };
    let before = stored(&cell);
    let gate = StandbyGate::qualified();
    let world = &mut cell.fixture.world;
    let refused = cell.zone.actuate(&gate, &planned, cell.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    assert_eq!(stored(&cell), before);
}

/// The directory of `zone`'s listing one version later, with `owner`'s request key or report key derived from
/// another host key and every other key as the fixture derives it.
fn rekeyed_directory(
    zone: &Zone,
    request: bool,
) -> crate::failover::zone_loop::directory::Directory<
    crate::failover::zone_loop::directory::ReconcilerProjection,
> {
    use crate::failover::report::ReportKey;
    use crate::failover::zone_loop::directory::{DerivedKey, Directory};
    let mut listing = zone.fixture.listing.clone().unwrap();
    listing.version += 1;
    let mut keys = super::directory::report_keys(&listing);
    for (at, key) in &mut keys {
        if *at != host(OWNER) {
            continue;
        }
        match key {
            DerivedKey::Request(value) if request => *value = RequestKey::value(&host_key(90)),
            DerivedKey::Report(key) if !request => *key = ReportKey::derive(&host_key(90)),
            _ => {}
        }
    }
    Directory::new(listing, keys).unwrap()
}

/// TICK-ORDER, for a key the loop admits behind a survey. The gate has admitted a transfer whose first copy is
/// due, and a survey is taken over repeated reports. A standalone `observe` then admits a later directory that
/// changes only the owner's request key. `ZoneLoop::observe` withdraws the
/// survey's identity, so
/// `actuate` refuses the survey `Superseded` and no request leaves under the earlier key. The next survey of
/// that directory sends the transfer's one request, which opens under the new key and not under the earlier one.
/// An `observe` that admits a directory changing only the owner's report key withdraws a survey in the same way.
#[test]
fn actuate_refuses_a_survey_taken_before_the_loop_admitted_a_host_s_new_request_or_report_key() {
    use crate::failover::zone_loop::actuate::Discard;
    let gate = StandbyGate::qualified();
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!(zone.unreleased(), 1);
    assert_eq!(zone.fixture.world.requests.len(), 0);
    let due = zone.survey();
    let rotated = rekeyed_directory(&zone, true);
    let world = &mut zone.fixture.world;
    let observed = (zone.fixture.zone).observe(Ok(rotated.clone()), world, zone.now_us);
    assert!(observed.zone.is_ok());
    let world = &mut zone.fixture.world;
    let refused = (zone.fixture.zone).actuate(&gate, &due, zone.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    assert_eq!(zone.fixture.world.requests.len(), 0);
    let world = &mut zone.fixture.world;
    let own = (zone.fixture.zone).survey(Ok(rotated.clone()), world, zone.now_us);
    let world = &mut zone.fixture.world;
    let admitted = (zone.fixture.zone).actuate(&gate, &own, zone.now_us, world);
    assert_eq!(admitted.err(), None);
    let [(to, bytes)] = &zone.fixture.world.requests[..] else {
        panic!("{} requests", zone.fixture.world.requests.len());
    };
    assert_eq!(*to, host(OWNER));
    let admitted_key = rotated.keys().request(host(OWNER)).unwrap();
    assert!(decode(bytes, *to, &admitted_key).is_ok());
    let earlier_key = RequestKey::derive(&host_key(OWNER));
    assert!(decode(bytes, *to, &earlier_key).is_err());

    let mut zone = Zone::new();
    zone.publish();
    let read = zone.survey();
    let rotated = rekeyed_directory(&zone, false);
    let world = &mut zone.fixture.world;
    let observed = (zone.fixture.zone).observe(Ok(rotated), world, zone.now_us);
    assert!(observed.zone.is_ok());
    let world = &mut zone.fixture.world;
    let refused = (zone.fixture.zone).actuate(&gate, &read, zone.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
}

/// TICK-ORDER: `ZoneLoop::observe` revokes the latest survey identity on entry, even when the tick stays unchanged.
#[test]
fn actuate_sends_no_due_copy_on_a_survey_taken_before_the_loop_admitted_the_target_s_new_color() {
    use crate::failover::zone_loop::actuate::Discard;
    let gate = StandbyGate::qualified();
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!(zone.unreleased(), 1);
    assert_eq!(zone.fixture.world.requests.len(), 0);
    let due = zone.survey();
    let recolor = |zone: &mut Zone, color: Color| {
        let listing = zone.fixture.listing.as_mut().unwrap();
        listing.version += 1;
        let target = |entry: &&mut crate::failover::zone_loop::directory::HostEntry| {
            entry.host == host(TARGET)
        };
        let target = listing.hosts.iter_mut().find(target).unwrap();
        std::mem::replace(&mut target.placement.color, color)
    };
    let owner = zone
        .fixture
        .directory()
        .host(host(OWNER))
        .unwrap()
        .placement;
    let apart = recolor(&mut zone, owner.color);
    assert_ne!(apart, owner.color);
    let recolored = Ok(zone.fixture.directory());
    let world = &mut zone.fixture.world;
    let observed = (zone.fixture.zone).observe(recolored, world, zone.now_us);
    assert!(observed.zone.is_ok());
    let world = &mut zone.fixture.world;
    let refused = (zone.fixture.zone).actuate(&gate, &due, zone.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    assert_eq!(zone.fixture.world.requests.len(), 0);
    let own = zone.survey();
    zone.actuated(own);
    assert_eq!(
        zone.fixture.world.requests.len(),
        0,
        "the gate holds the delivery while the target shares the owner's color"
    );
    recolor(&mut zone, apart);
    let sent = (0..10).any(|_| {
        zone.step();
        !zone.fixture.world.requests.is_empty()
    });
    assert!(
        sent,
        "the copy leaves once the target's color differs from the owner's"
    );
    assert_eq!(zone.requests().len(), 1);
}

/// TICK-ORDER, for a report the loop accepts behind a survey. The owner's last report is older than the fresh
/// window when a survey is taken, so that survey's gate view would refuse a handoff `Stale`. The owner then
/// publishes a report that names a self-suspicion dwell, a standalone `observe` accepts it, and the directory and
/// the moves stand as they stood. The loop's report memory now reads the owner fresh, which the deploy phase
/// would pair with the earlier report the survey holds. `ZoneLoop::observe` withdraws the survey's identity, so
/// `actuate`
/// refuses the survey `Superseded`, the gate decides nothing and no request leaves; the next survey holds the
/// accepted report and the gate refuses the handoff `Hosts`.
#[test]
fn actuate_refuses_a_survey_taken_before_the_loop_accepted_a_newer_report() {
    use crate::failover::zone_loop::actuate::Discard;
    let gate = StandbyGate::qualified();
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    zone.silent.push(OWNER);
    for _ in 0..4 {
        zone.step();
    }
    zone.publish();
    let stale = zone.survey();
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let before = zone.fixture.zone.deployed().cloned();
    zone.silent.clear();
    zone.fixture.suspects.insert(OWNER, 1);
    zone.publish_only(OWNER);
    let directory = Ok(zone.fixture.directory());
    let world = &mut zone.fixture.world;
    let observed = (zone.fixture.zone).observe(directory, world, zone.now_us);
    assert!(observed.zone.is_ok());
    let world = &mut zone.fixture.world;
    let refused = (zone.fixture.zone).actuate(&gate, &stale, zone.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    assert_eq!(zone.fixture.zone.deployed().cloned(), before);
    assert_eq!(zone.fixture.world.requests.len(), 0);
    let own = zone.survey();
    zone.actuated(own);
    let decided = zone.fixture.zone.deployed().unwrap();
    assert_eq!(decided.decisions, [Decision::Refused(Reason::Hosts)]);
    assert_eq!(zone.fixture.world.requests.len(), 0);
}

/// TICK-ORDER, for a report the loop accepts behind a survey whose deploy phase has a copy to send. The gate has
/// admitted a transfer, and the survey whose actuation would send its first copy is taken. A host of the zone then
/// publishes a report that names a self-suspicion dwell and a standalone `observe` accepts it. `actuate` refuses
/// the survey `Superseded` and no copy leaves. The next survey holds the accepted report, so the gate holds the
/// delivery while the host suspects itself, and the one copy leaves on a tick after the host's report names no
/// dwell.
#[test]
fn actuate_sends_no_due_copy_on_a_survey_taken_before_the_loop_accepted_a_newer_report() {
    use crate::failover::zone_loop::actuate::Discard;
    let gate = StandbyGate::qualified();
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!(zone.unreleased(), 1);
    assert_eq!(zone.fixture.world.requests.len(), 0);
    zone.publish();
    let due = zone.survey();
    zone.fixture.suspects.insert(BYSTANDER, 1);
    zone.publish_only(BYSTANDER);
    let directory = Ok(zone.fixture.directory());
    let world = &mut zone.fixture.world;
    let observed = (zone.fixture.zone).observe(directory, world, zone.now_us);
    assert!(observed.zone.is_ok());
    let world = &mut zone.fixture.world;
    let refused = (zone.fixture.zone).actuate(&gate, &due, zone.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    assert_eq!(zone.fixture.world.requests.len(), 0);
    let own = zone.survey();
    zone.actuated(own);
    assert_eq!(
        zone.fixture.world.requests.len(),
        0,
        "the gate holds the delivery while a host suspects itself"
    );
    zone.fixture.suspects.clear();
    let sent = (0..10).any(|_| {
        zone.step();
        !zone.fixture.world.requests.is_empty()
    });
    assert!(sent, "the copy leaves once no host suspects itself");
    assert_eq!(zone.requests().len(), 1);
}

/// A zone of six hosts and two shards with a deploy phase open at a cap of two hosts and two transfers. Shard 1 of
/// host 2 names host 1 standby and shard 2 of host 3 names host 5. Hosts 1 and 5 alone differ from both owners in
/// color, and host 5 shares host 2's partition, so host 1 is shard 1's one candidate and, once host 5 is lost,
/// shard 2's.
fn shared_candidate() -> Actuated {
    shared_candidate_under(600 * S)
}

fn shared_candidate_under(progress_us: u64) -> Actuated {
    let mut cell = Actuated::new(6, 2);
    cell.fixture.waiting = true;
    for entry in &mut cell.fixture.listing.as_mut().unwrap().hosts {
        entry.placement.color = Color(u16::from(matches!(entry.host.get(), 1 | 5)));
    }
    for _ in 0..40 {
        if cell.designated() {
            break;
        }
        turn_over(&mut cell, None);
    }
    assert_eq!(
        (cell.shard(1).standby, cell.shard(2).standby),
        (Some(host(1)), Some(host(5)))
    );
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(2, 2, 10 * S, progress_us, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let opened = cell.zone.open_served(&gate, bounds, deadline(), 100);
    assert_eq!(opened, Ok(()));
    assert_eq!(
        cell.zone
            .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us),
        Some(Ok(()))
    );
    for _ in 0..3 {
        turn_over(&mut cell, None);
    }
    cell
}

/// A `Handoff` of shard `number` at its record's tenure.
fn handoff_of(cell: &Actuated, number: u32) -> Command {
    let record = cell.shard(number);
    Command::Handoff {
        id: ExitOperation::new([7; 16]).unwrap(),
        shard: record.shard,
        generation: record.generation,
        attempts: record.attempts,
    }
}

/// An exit of status `status` on the owner entry of shard 2, under an operation the gate admitted no action for.
fn exit_of_shard_2(status: ExitStatus) -> Option<(u32, Exit)> {
    let operation = ExitOperation::new([9; 16]).unwrap();
    Some((2, Exit { operation, status }))
}

/// Whether `survey` plans the designation of host 1, the transfer's target, for shard 2.
fn designates_the_target(survey: &Survey) -> bool {
    let named = |step: &Step| matches!(*step, Step::Designate { shard, host: named, .. } if shard.get() == 2 && named == host(1));
    survey.plan().steps.iter().any(named)
}

/// APART at the loop's survey, for a transfer's target. The gate refuses a transfer onto the standby of another
/// owner in flight, so a survey plans no designation that names an unreleased transfer's target the standby of such
/// an owner: the record would then hold the pair the gate refuses. The designation goes ahead for an owner out of
/// flight, for an owner that reads lost, for a host that is no transfer's target, and for a shard of the
/// transfer's own host.
#[test]
fn a_survey_plans_no_designation_of_an_unreleased_transfer_s_target_for_another_owner_in_flight() {
    let draining = exit_of_shard_2(ExitStatus::Draining);
    let mut cell = shared_candidate();
    cell.lose(5);
    for _ in 0..40 {
        if cell.shard(2).standby == Some(host(1)) {
            break;
        }
        turn_over(&mut cell, None);
    }
    for _ in 0..3 {
        turn_over(&mut cell, None);
    }
    cell.zone.command(handoff_of(&cell, 1)).unwrap();
    turn_over(&mut cell, draining);
    assert_eq!(
        cell.zone.deployed().unwrap().decisions,
        [Decision::Refused(Reason::OwnerInFlight)],
        "the gate refuses a transfer onto the standby of another owner in flight"
    );

    let mut cell = shared_candidate();
    cell.zone.command(handoff_of(&cell, 1)).unwrap();
    turn_over(&mut cell, None);
    let admitted = cell.zone.deployed().unwrap().clone();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    cell.lose(5);
    let mut planned = Vec::new();
    let mut enrolled = 0;
    for _ in 0..60 {
        let survey = turn_over(&mut cell, draining);
        planned.push(designates_the_target(&survey));
        enrolled += usize::from(cell.volume(2).enrolled(host(1)).is_some());
        if enrolled == 3 {
            break;
        }
    }
    assert_eq!(enrolled, 3, "the loop enrolls host 1 for shard 2");
    let unreleased = cell.zone.deploy.as_ref().unwrap().gate().unreleased();
    assert_eq!(unreleased.count(), 1, "the transfer stays in flight");
    assert!(
        !planned.contains(&true),
        "a survey designates the transfer's target for an owner in flight: {planned:?}"
    );
    assert_eq!(cell.shard(2).standby, Some(host(5)));

    let paired = surveyed_over(&mut cell, draining);
    let step = |number: u32, host| Step::Designate {
        shard: crate::net::ownership::Shard::new(number).unwrap(),
        host,
        target: crate::failover::retire::Target::of(&cell.shard(number)),
    };
    let mut plan = paired.plan().clone();
    plan.steps = vec![step(2, host(1)), step(2, host(4)), step(1, host(1))];
    let deploy = cell.zone.deploy.as_ref();
    crate::failover::zone_loop::deploy::withhold(deploy, paired.observation(), &mut plan);
    assert_eq!(
        plan.steps,
        [step(2, host(4)), step(1, host(1))],
        "a host that is no transfer's target and a shard of the transfer's own host take their designations"
    );

    let exited = surveyed_over(&mut cell, exit_of_shard_2(ExitStatus::Exited));
    assert!(
        designates_the_target(&exited),
        "an owner out of flight takes the target: {:?}",
        exited.plan().steps
    );
    let again = surveyed_over(&mut cell, draining);
    assert!(!designates_the_target(&again), "{:?}", again.plan().steps);

    cell.lose(3);
    let lost = crate::failover::zone_loop::evidence::HostEvidence::Lost;
    let reads_lost = |survey: &Survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        (view.hosts.iter()).any(|view| view.entry.host == host(3) && view.verdict == lost)
    };
    let survey = (0..12)
        .map(|_| {
            cell.now_us += 10 * S;
            surveyed_over(&mut cell, draining)
        })
        .find(reads_lost)
        .expect("the terminated owner reads lost");
    assert!(
        designates_the_target(&survey),
        "a lost owner's shard takes the target: {:?}",
        survey.plan().steps
    );
}

/// A transfer admitted on the tick before its target's designation for another owner in flight would be planned
/// sends its one request on the next tick. Were that designation written, its tick would hold the send and each
/// later tick would refuse it `OwnerInFlight` while that owner's exit lasts.
#[test]
fn a_transfer_admitted_a_tick_before_its_target_s_withheld_designation_sends_its_request() {
    let draining = exit_of_shard_2(ExitStatus::Draining);
    let mut cell = shared_candidate();
    cell.lose(5);
    let attaches = |step: &Step| matches!(*step, Step::Attach { shard, .. } if shard.get() == 2);
    let mut commanded = false;
    for _ in 0..40 {
        let survey = surveyed_over(&mut cell, draining);
        if survey.plan().steps.iter().any(attaches) {
            cell.zone.command(handoff_of(&cell, 1)).unwrap();
            commanded = true;
        }
        cell.actuate(&survey);
        cell.enroll_listed();
        cell.now_us += 10 * S;
        if commanded {
            break;
        }
    }
    let admitted = cell.zone.deployed().unwrap().clone();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    assert!(
        cell.volume(2).enrolled(host(1)).is_some(),
        "the target's pair for shard 2 enrolls on the tick of the admission"
    );
    let mut sent = Vec::new();
    let mut states = Vec::new();
    for _ in 0..2 {
        turn_over(&mut cell, draining);
        let outcome = cell.zone.deployed().unwrap();
        sent.push(cell.fixture.world.requests.len());
        states.push((outcome.state, outcome.reason));
    }
    assert_eq!(
        sent,
        [1, 1],
        "the request leaves on the tick after its admission: {states:?}"
    );
    let to: Vec<_> = (cell.fixture.world.requests.iter())
        .map(|(to, _)| *to)
        .collect();
    assert_eq!(to, [host(2)]);
}

#[test]
fn a_first_copy_leaves_ahead_of_an_older_action_s_resend() {
    let mut cell = shared_candidate();
    cell.fixture.world.deliveries.push_back(Delivery::Unknown);
    cell.zone.command(handoff_of(&cell, 1)).unwrap();
    turn_over(&mut cell, None);
    turn_over(&mut cell, None);
    assert_eq!(cell.fixture.world.requests.len(), 1);
    let config = cell.bounds.config().clone();
    let period_us = config.report_period_us + config.tick_us;
    let resend_us = u64::from(deadline().get()).max(period_us);
    let sent_us = cell.now_us - config.tick_us;
    while cell.now_us + config.tick_us < sent_us + resend_us {
        turn_over(&mut cell, None);
    }
    let second = cell.shard(2);
    let command = Command::Handoff {
        id: ExitOperation::new([8; 16]).unwrap(),
        shard: second.shard,
        generation: second.generation,
        attempts: second.attempts,
    };
    cell.zone.command(command).unwrap();
    turn_over(&mut cell, None);
    let admitted = cell.zone.deployed().unwrap().clone();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    assert_eq!(cell.fixture.world.requests.len(), 1);
    assert!(cell.now_us >= sent_us + resend_us);
    cell.call_us = config.tick_us;
    turn_over(&mut cell, None);
    let to: Vec<_> = (cell.fixture.world.requests.iter())
        .map(|(to, _)| *to)
        .collect();
    assert_eq!(to, [cell.shard(1).owner, second.owner]);
    cell.call_us = 0;
    turn_over(&mut cell, None);
    let resent = cell.fixture.world.requests.last().map(|(to, _)| *to);
    assert_eq!(cell.fixture.world.requests.len(), 3);
    assert_eq!(resent, Some(cell.shard(1).owner));
}

#[test]
fn a_resend_on_its_last_tick_inside_the_progress_bound_leaves_ahead_of_a_first_copy() {
    let mut cell = shared_candidate_under(41 * S);
    let tick_us = cell.bounds.config().tick_us;
    cell.fixture.world.deliveries.push_back(Delivery::Unknown);
    cell.zone.command(handoff_of(&cell, 1)).unwrap();
    turn_over(&mut cell, None);
    turn_over(&mut cell, None);
    assert_eq!(cell.fixture.world.requests.len(), 1);
    turn_over(&mut cell, None);
    let second = cell.shard(2);
    let command = Command::Handoff {
        id: ExitOperation::new([8; 16]).unwrap(),
        shard: second.shard,
        generation: second.generation,
        attempts: second.attempts,
    };
    cell.zone.command(command).unwrap();
    cell.stall_us = Some(tick_us);
    turn_over(&mut cell, None);
    let admitted = cell.zone.deployed().unwrap().clone();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    turn_over(&mut cell, None);
    assert_eq!(cell.fixture.world.requests.len(), 1);
    cell.stall_us = Some(0);
    cell.call_us = tick_us;
    turn_over(&mut cell, None);
    let to: Vec<_> = (cell.fixture.world.requests.iter())
        .map(|(to, _)| *to)
        .collect();
    assert_eq!(to, [cell.shard(1).owner, cell.shard(1).owner]);
}

#[test]
fn a_resend_that_a_late_entry_of_the_next_tick_would_carry_past_the_bound_leaves_ahead_of_a_first_copy()
 {
    let mut cell = shared_candidate_under(41 * S);
    let tick_us = cell.bounds.config().tick_us;
    cell.fixture.world.deliveries.push_back(Delivery::Unknown);
    cell.zone.command(handoff_of(&cell, 1)).unwrap();
    turn_over(&mut cell, None);
    turn_over(&mut cell, None);
    let first_us = cell.now_us - tick_us;
    assert_eq!(cell.fixture.world.requests.len(), 1);
    turn_over(&mut cell, None);
    let second = cell.shard(2);
    let command = Command::Handoff {
        id: ExitOperation::new([8; 16]).unwrap(),
        shard: second.shard,
        generation: second.generation,
        attempts: second.attempts,
    };
    cell.zone.command(command).unwrap();
    cell.stall_us = Some(tick_us);
    turn_over(&mut cell, None);
    let admitted = cell.zone.deployed().unwrap().clone();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    assert_eq!(cell.fixture.world.requests.len(), 1);
    assert_eq!(cell.now_us - first_us, 30 * S);
    cell.stall_us = Some(0);
    cell.call_us = tick_us;
    turn_over(&mut cell, None);
    let to: Vec<_> = (cell.fixture.world.requests.iter())
        .map(|(to, _)| *to)
        .collect();
    assert_eq!(to, [cell.shard(1).owner, cell.shard(1).owner]);
    cell.call_us = 0;
    cell.lag_us = 2 * S;
    turn_over(&mut cell, None);
    let halted = cell.zone.deployed().unwrap();
    let halt = (halted.state, halted.reason);
    assert_eq!(halt, (State::Halted, Some(Reason::ProgressUnverified)));
    assert_eq!(cell.fixture.world.requests.len(), 2);
}

#[test]
fn a_resend_whose_first_copy_a_hold_delayed_waits_behind_a_first_copy_while_its_bound_leaves_it_a_tick()
 {
    let mut cell = shared_candidate_under(41 * S);
    let tick_us = cell.bounds.config().tick_us;
    let hold = |cell: &mut Actuated, held: bool| {
        let listing = cell.fixture.listing.as_mut().unwrap();
        listing.version += 1;
        listing.zone_hold = held;
    };
    cell.fixture.world.deliveries.push_back(Delivery::Unknown);
    cell.zone.command(handoff_of(&cell, 1)).unwrap();
    turn_over(&mut cell, None);
    let admitted_us = cell.now_us - tick_us;
    hold(&mut cell, true);
    for _ in 0..4 {
        turn_over(&mut cell, None);
    }
    assert_eq!(cell.fixture.world.requests.len(), 0);
    hold(&mut cell, false);
    turn_over(&mut cell, None);
    let first_us = cell.now_us - tick_us;
    assert_eq!(cell.fixture.world.requests.len(), 1);
    let second = cell.shard(2);
    let command = Command::Handoff {
        id: ExitOperation::new([8; 16]).unwrap(),
        shard: second.shard,
        generation: second.generation,
        attempts: second.attempts,
    };
    cell.zone.command(command).unwrap();
    turn_over(&mut cell, None);
    let admitted = cell.zone.deployed().unwrap().clone();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    assert_eq!(cell.fixture.world.requests.len(), 1);
    assert_eq!(
        (cell.now_us - admitted_us, cell.now_us - first_us),
        (70 * S, 20 * S),
        "the resend is due 70 s behind the admission and 20 s behind the first copy"
    );
    cell.call_us = tick_us;
    turn_over(&mut cell, None);
    let to: Vec<_> = (cell.fixture.world.requests.iter())
        .map(|(to, _)| *to)
        .collect();
    assert_eq!(
        to,
        [cell.shard(1).owner, second.owner],
        "the latest entry of the next actuation stands 40 s less a microsecond behind the first copy, inside \
         the bound of 41 s, so the first copy takes the tick's one delivery"
    );
    cell.call_us = 0;
    turn_over(&mut cell, None);
    let resent = cell.fixture.world.requests.last().map(|(to, _)| *to);
    assert_eq!(cell.fixture.world.requests.len(), 3);
    assert_eq!(resent, Some(cell.shard(1).owner));
    assert_ne!(cell.zone.deployed().unwrap().state, State::Halted);
}

/// The owner of shard `number` restarts in place: the record's `E` rises by one and its host reports the build `NEW`.
fn restart_in_place(cell: &mut Actuated, number: u32) {
    let record = cell.shard(number);
    let mut client = super::actuate::owner(cell.store());
    let read = client
        .read::<ShardRecord>(Key::Shard(record.shard))
        .unwrap();
    client.bump(&read).unwrap();
    cell.fixture.digests.insert(record.owner.get(), NEW);
}

/// The record of shard `number` names a checkpoint of its own tenure, which gives a verified restart its full
/// evidence.
fn name_checkpoint(cell: &mut Actuated, number: u32) {
    let mut client = super::actuate::owner(cell.store());
    let read = client
        .read::<ShardRecord>(Key::Shard(cell.shard(number).shard))
        .unwrap();
    let record = *read.value();
    let generation = u32::try_from(record.generation.get()).unwrap();
    let session = crate::net::ownership::session_of(generation, record.attempts * 2);
    let checkpoint = Some(crate::failover::records::NamedCheckpoint {
        session,
        units: 1,
        ..Default::default()
    });
    let named = ShardRecord {
        checkpoint,
        ..record
    };
    client.replace(&read, named).unwrap();
}

/// APART at the loop's survey, for each way the gate counts an owner in flight. Host 2 owns shards 1 and 5 and is
/// alone in the wave's color; host 3 hands shard 2 off to host 4. While host 2's restart of shard 1 is unreleased,
/// and then while the verified restart leaves host 2 in flight by its wave slot alone (shard 5 owes its restart and
/// waits for the canary's full evidence), `withhold` drops a designation for shard 5 of the transfer's target or of
/// the transfer's host, and a designation of host 2 for the transfer's shard. It keeps a designation of a host out
/// of flight and one for a shard whose owner is out of flight. Once both restarts read their evidence, host 2
/// holds no slot and every designation goes ahead.
#[test]
fn a_survey_reads_an_owner_in_flight_by_its_unreleased_action_and_by_its_wave_slot() {
    let mut cell = Actuated::new(4, 5);
    cell.fixture.waiting = true;
    for entry in &mut cell.fixture.listing.as_mut().unwrap().hosts {
        entry.placement.color = Color([1, 2, 0, 1][entry.host.get() as usize - 1]);
    }
    for (number, standby) in [(1, 1), (2, 4), (3, 3), (4, 3), (5, 1)] {
        super::survey::designate_attached(&mut cell.fixture, number, host(standby));
    }
    for number in 1..=4 {
        cell.fixture.digests.insert(number, OLD);
    }
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(2, 2, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let opened = cell.zone.open_served(&gate, bounds, deadline(), 100);
    assert_eq!(opened, Ok(()));
    assert_eq!(
        cell.zone
            .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us),
        Some(Ok(()))
    );
    for _ in 0..6 {
        turn_over(&mut cell, None);
    }
    cell.zone.phased(start_of(Color(2))).unwrap();
    turn_over(&mut cell, None);
    let started = cell.zone.deployed().unwrap().clone();
    assert_eq!(started.decisions, [Decision::Accepted]);
    assert_eq!(
        started
            .admitted
            .iter()
            .map(|action| action.shard.0.get())
            .collect::<Vec<_>>(),
        [1],
        "{started:?}"
    );
    cell.zone.command(handoff_of(&cell, 2)).unwrap();
    turn_over(&mut cell, None);
    let handed = cell.zone.deployed().unwrap().clone();
    assert!(
        matches!(handed.decisions[..], [Decision::Admitted(_)]),
        "{handed:?}"
    );
    let admitted: Vec<_> = (started.admitted.iter())
        .chain(&handed.admitted)
        .copied()
        .collect();
    assert_eq!(admitted.len(), 2);
    assert_eq!(
        cell.zone.unreleased().unwrap(),
        admitted,
        "the readback holds both rows in admission order, each as its tick admitted it"
    );
    let unreleased = |cell: &Actuated| -> Vec<u64> {
        let rows = cell.zone.unreleased().unwrap();
        rows.iter().map(|action| action.host.get()).collect()
    };
    let step = |cell: &Actuated, number: u32, named: u64| Step::Designate {
        shard: crate::net::ownership::Shard::new(number).unwrap(),
        host: host(named),
        target: crate::failover::retire::Target::of(&cell.shard(number)),
    };
    let kept = |cell: &mut Actuated| -> Vec<(u32, u64)> {
        let survey = surveyed_over(cell, None);
        let mut plan = survey.plan().clone();
        plan.steps = [(5, 4), (5, 3), (2, 2), (5, 1), (4, 4)]
            .map(|(number, named)| step(cell, number, named))
            .to_vec();
        let deploy = cell.zone.deploy.as_ref();
        crate::failover::zone_loop::deploy::withhold(deploy, survey.observation(), &mut plan);
        (plan.steps.iter())
            .map(|step| match *step {
                Step::Designate { shard, host, .. } => (shard.get(), host.get()),
                _ => unreachable!("the plan holds designations alone"),
            })
            .collect()
    };
    assert_eq!(unreleased(&cell), [2, 3]);
    assert_eq!(
        kept(&mut cell),
        [(5, 1), (4, 4)],
        "an owner with an unreleased restart"
    );

    restart_in_place(&mut cell, 1);
    for _ in 0..3 {
        turn_over(&mut cell, None);
    }
    assert_eq!(unreleased(&cell), [3], "the restart of shard 1 is verified");
    let waiting = cell.zone.deployed().unwrap();
    assert_eq!(
        (waiting.state, waiting.reason),
        (State::Verifying, Some(Reason::Canary)),
        "shard 5 owes its restart and waits for the canary's full evidence"
    );
    assert_eq!(
        kept(&mut cell),
        [(5, 1), (4, 4)],
        "an owner in flight by its wave slot alone"
    );

    name_checkpoint(&mut cell, 1);
    for _ in 0..2 {
        turn_over(&mut cell, None);
    }
    assert_eq!(unreleased(&cell), [3, 2], "shard 5's restart is admitted");
    restart_in_place(&mut cell, 5);
    for _ in 0..3 {
        turn_over(&mut cell, None);
    }
    assert_eq!(unreleased(&cell), [3], "the restart of shard 5 is verified");
    assert_eq!(
        kept(&mut cell),
        [(5, 4), (5, 3), (2, 2), (5, 1), (4, 4)],
        "an owner whose shards hold their evidence is out of flight"
    );
}

#[test]
fn a_committed_transfer_keeps_its_slot_until_the_loop_names_and_enrolls_a_standby_again() {
    let mut cell = Actuated::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let before = cell.shard(1);
    let (outgoing, target) = (before.owner, before.standby.unwrap());
    let gate = StandbyGate::qualified();
    let opened = cell.zone.open_served(&gate, gate_bounds(), deadline(), 100);
    assert_eq!(opened, Ok(()));
    assert_eq!(
        cell.zone
            .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us),
        Some(Ok(()))
    );
    let operation = ExitOperation::new([7; 16]).unwrap();
    let handoff = Command::Handoff {
        id: operation,
        shard: before.shard,
        generation: before.generation,
        attempts: before.attempts,
    };
    for _ in 0..3 {
        turn_over(&mut cell, None);
    }
    cell.zone.command(handoff.clone()).unwrap();
    turn_over(&mut cell, None);
    let admitted = cell.zone.deployed().unwrap().clone();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    // The owner withdrew for the plan: its entry of the shard holds the planned cause beside the exit's label.
    let withdrawn = |owned: &mut VolumeEntry| {
        owned.serving = Some(Serving::Withdrawn);
        owned.withdrawal = Some(Withdrawal::Planned);
        owned.exit = Some(Exit {
            operation,
            status: ExitStatus::Withdrawn,
        });
    };
    let census = super::actuate::census_of(cell.store());
    let survey = turn_over(&mut cell, None);
    assert_eq!(census_steps(&survey), 0, "{:?}", survey.plan().steps);
    for _ in 0..3 {
        let survey = turn_as(&mut cell, withdrawn);
        assert_eq!(census_steps(&survey), 0, "{:?}", survey.plan().steps);
    }
    assert_eq!(super::actuate::census_of(cell.store()), census);
    assert_eq!(unreleased_of(&cell), 1);
    move_to_standby(&cell, 1);
    let committed = cell.shard(1);
    assert_eq!(
        (committed.owner, committed.standby, committed.attempts),
        (target, None, before.attempts + 2)
    );
    let mut named = None;
    let mut released = None;
    for round in 0..60 {
        turn_as(&mut cell, lineage);
        let standby = cell.shard(1).standby;
        if standby.is_some() && named.is_none() {
            named = Some(round);
        }
        if unreleased_of(&cell) == 0 {
            released = Some(round);
            break;
        }
        let held = super::actuate::census_of(cell.store()).map_or(0, |census| census.len());
        assert!(held <= 8, "round {round}: {held} census entries");
    }
    let (named, released) = (named.unwrap(), released.unwrap());
    assert_eq!(
        released,
        named + 1,
        "the slot ends on the first survey that reads the standby named"
    );
    let after = cell.shard(1);
    assert_ne!(after.standby, Some(target));
    assert!(cell.volume(1).enrolled(after.standby.unwrap()).is_some());
    assert_eq!(
        (after.generation, after.active, after.owner),
        (before.generation, before.active, target)
    );
    let to: Vec<_> = (cell.fixture.world.requests.iter())
        .map(|(to, _)| *to)
        .collect();
    assert_eq!(to, [outgoing]);
    // A transfer's row reads unverified, verified, abandoned or replaced. The released one stands verified: none
    // stands unreleased, and the gate hands on no abandoned and no replaced row. The gate still holds that row,
    // since it answers a copy of the handoff from the row under the operation.
    let handed = cell.zone.handover().unwrap();
    assert_eq!(handed.abandoned(), []);
    assert_eq!(handed.replaced(), []);
    assert_eq!(
        answered_from_receipt(&mut cell, handoff, lineage),
        operation
    );
    cell.clean();
}

/// Queues `copy`, a `Handoff` under an id the gate of `cell`'s loop took before, and ticks the loop once more over
/// the reports of [`surveyed_as`]. Returns the id of the action the gate answers the copy with from the row it
/// holds as the handoff's receipt ([`Detail::Receipt`]). A gate that holds no row for the copy decides it as a new
/// command, and no receipt marks that answer.
fn answered_from_receipt(
    cell: &mut Actuated,
    copy: Command,
    edit: impl Fn(&mut VolumeEntry),
) -> ExitOperation {
    cell.zone.command(copy).unwrap();
    turn_as(cell, edit);
    let answered = cell.zone.deployed().unwrap();
    match (&answered.decisions[..], &answered.details[..]) {
        ([Decision::Admitted(held)], [Some(Detail::Receipt)]) => held.id,
        answer => panic!("no receipt answers the copy of the handoff: {answer:?}"),
    }
}

/// The report the agent of `record`'s owner seals over `status` on its first turn, as the production reader decodes
/// it under the agent fixture's key of that owner alone. The cell's directory gives the host another report key, so
/// the loop's own intake refuses the sealed bytes and [`handed`] puts the decoded report into a survey.
fn reported(record: &ShardRecord, status: crate::host::link::Status) -> HostReport {
    use crate::failover::detect::tests::clock;
    use crate::host::agent::tests::{directory, reader_key};
    use crate::host::agent::{Inputs, Synced};
    use crate::host::duties::STATUS_US;
    use crate::host::incarnation::tests::agent_on;
    let own = record.owner;
    let peer = record.standby.expect("the record names a standby");
    let (mut agent, placement) = agent_on(own, peer);
    let inputs = Inputs {
        statuses: &[status],
        sync: Some(Synced {
            records: &[*record],
            directory: &directory(1, &placement),
        }),
        clock: clock(STATUS_US),
        ..Inputs::NONE
    };
    let turned = agent.turn(STATUS_US, inputs);
    assert_eq!(turned.refused, [], "the agent takes the record's sync");
    let sealed = turned.report;
    let sealed = sealed.expect("the agent seals a report on its first turn");
    let owner_key = |writer| reader_key(writer).filter(|_| writer == own);
    let mut reader = crate::failover::report::Reader::default();
    reader.accept(&sealed, owner_key).unwrap()
}

/// Puts `report` in the place of the report `survey` holds for the host that wrote it. The actuation's readers of the
/// host's report take it from there: the gate for the owner's exits, and the resend for an answer to its request. The
/// survey's plan and status, the host's freshness and stated instances, and the entries and holds that each shard's
/// view took from the host's report stay those of the report the fixture published.
fn handed(survey: &mut Survey, report: &HostReport) {
    let view = survey.edit().observation.zone.as_mut().unwrap();
    let mut hosts = view.hosts.iter_mut();
    let own = hosts.find(|held| held.entry.host == report.writer.host);
    own.unwrap().report = Some(std::sync::Arc::new(report.clone()));
}

/// A cell whose last shard holds `record` itself. The directory lists each host the record names, with the standby in
/// another color than the owner, as a transfer's admission asks. The census lists the standby's slot. The store and
/// the zone's listing hold each volume the record names, attached to its hosts, with the owner's and the standby's
/// pairs enrolled in the active one. The listing drops the volume the fixture made for that shard, and the store
/// keeps that volume's record.
fn seated(record: &ShardRecord) -> Actuated {
    use crate::failover::records::{ERA, EventKind};
    let standby = record.standby.expect("the record names a standby");
    let number = record.shard.get();
    let spare_host = record.spare.map(|(_, host)| host);
    let last = spare_host.into_iter().chain([record.owner, standby]).max();
    let mut cell = Actuated::new(last.unwrap().get(), number);
    let hosts = &mut cell.fixture.listing.as_mut().unwrap().hosts;
    let color = |host| {
        hosts
            .iter()
            .find(|row| row.host == host)
            .unwrap()
            .placement
            .color
    };
    let other = Color(u16::from(color(record.owner) == Color(0)));
    let row = hosts.iter_mut().find(|row| row.host == standby);
    row.unwrap().placement.color = other;
    let made = cell.volume(number);
    let listed = &mut cell.fixture.world.volumes;
    listed.retain(|row| row.volume != made.volume);
    let unattached = |volume| VolumeRecord {
        volume,
        next: 0,
        pairs: Vec::new(),
        events: Vec::new(),
        ..made
    };
    let mut active = unattached(record.active);
    for host in [record.owner, standby] {
        active.push(EventKind::Attach, host, ERA).unwrap();
        let pair = super::survey::standby_pair(&active, host);
        let enrolled = active.enroll(host, pair, cell.bounds.bounds());
        active = enrolled.unwrap().unwrap();
    }
    let spare = record.spare.map(|(volume, host)| {
        let mut held = unattached(volume);
        held.push(EventKind::Attach, host, ERA).unwrap();
        held
    });
    let mut client = super::actuate::owner(cell.store());
    for held in std::iter::once(active).chain(spare) {
        let world = &mut cell.fixture.world;
        world.volume(held.volume, in_use());
        for host in held.live_hosts() {
            world.attach(held.volume, instance(host.get()));
        }
        client.create(Key::Volume(held.volume), held).unwrap();
    }
    super::actuate::plant_shard(&cell, number, |planted| *planted = *record);
    let slot = crate::failover::standbys::Entry {
        target: crate::failover::retire::Target::of(record),
        host: standby,
    };
    let census = crate::failover::standbys::tests::listing(ZONE, record.shard, slot);
    let mut reconciler = super::actuate::reconciler_client(cell.store());
    reconciler.create(Key::Standbys(ZONE), census).unwrap();
    cell
}

/// The ticks of a zone loop over a cell [`seated`] on `record`, whose owner publishes each of `reports` in turn, one a
/// tick: the bytes that the agent fixture of that host sealed. One loop runs the whole stream, so each tick plans
/// behind what the loop kept of the ticks ahead of it. The directory gives the host that fixture's report key from its
/// next version on, so the loop's own intake reads the bytes, and behind each tick the latest report that the loop holds
/// of the host is the one published, and the store holds the shard's record as it was seated. Every other host reports
/// what its records ask. `reports` holds at least one.
pub(crate) fn ticked_behind(
    record: &ShardRecord,
    reports: &[Vec<u8>],
) -> Vec<crate::failover::zone_loop::Tick> {
    use crate::failover::report::{Reader, ReportKey};
    use crate::failover::zone_loop::directory::{DerivedKey, Directory};
    assert!(!reports.is_empty(), "a report");
    let mut cell = seated(record);
    cell.run_until(40, Actuated::designated);
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.version += 1;
    let mut keys = super::directory::report_keys(&listing);
    for (host, key) in &mut keys {
        if *host == record.owner && matches!(key, DerivedKey::Report(_)) {
            let sealed_under = crate::host::agent::tests::host_key(*host);
            *key = DerivedKey::Report(ReportKey::derive(&sealed_under));
        }
    }
    let mut ticks = Vec::new();
    for report in reports {
        publish_waiting(&mut cell, |_| true, |_, _| true);
        (cell.fixture.world.reports).insert(record.owner, report.clone());
        cell.now_us += 10 * S;
        let directory = Directory::new(listing.clone(), keys.clone()).unwrap();
        let ticked = (cell.zone).tick(Ok(directory), &mut cell.fixture.world, cell.now_us);
        let sent = Reader::default().accept(report, crate::host::agent::tests::reader_key);
        let taken = cell.zone.reports.latest(record.owner);
        assert_eq!(taken.map(|taken| &**taken), sent.as_ref().ok());
        ticks.push(ticked);
        let stored = cell.shard(record.shard.get());
        assert_eq!(stored, *record, "behind tick {}", ticks.len());
    }
    ticks
}

/// Rebuilds the gate of a loop over a cell [`seated`] on `record` with the transfer `id` of its shard unreleased,
/// and ticks the loop while it reads the shard protected and its gate reads `report` in the owner's place. Behind
/// those ticks the shard moves to its standby, the target reports its own restart, the host fixture enrolls another
/// host's pair, and the loop names that host standby. Returns the first round that reads the new standby, with the
/// ids of the unreleased actions behind it. No halt stands behind that round, and the rows the gate then hands on
/// hold no abandoned action, spent or not, and no replaced one. On the tick behind that round the gate answers a
/// copy of the transfer's handoff from the row it holds under `id`.
fn unreleased_behind(
    record: &ShardRecord,
    id: ExitOperation,
    report: &HostReport,
) -> (usize, Vec<ExitOperation>) {
    use crate::failover::rollout::{Action, ActionKind};
    let mut cell = seated(record);
    let (number, target) = (record.shard.get(), record.standby.unwrap());
    cell.run_until(40, Actuated::designated);
    let gate = StandbyGate::qualified();
    let opened = cell.zone.open_served(&gate, gate_bounds(), deadline(), 100);
    assert_eq!(opened, Ok(()));
    let admission = cell.zone.reports.latest(target).unwrap();
    let transfer = Action {
        id,
        host: record.owner,
        shard: (record.shard, record.generation, record.attempts),
        volume: record.active,
        kind: ActionKind::Transfer { target },
        seen: Some((admission.writer.boot, admission.sequence)),
        admitted_us: cell.now_us,
        retry: 0,
        saved: true,
    };
    let rebuilt = (cell.zone).rebuild_deploy(vec![transfer], Vec::new(), None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    for _ in 0..3 {
        let mut survey = surveyed_over(&mut cell, None);
        let read = state_of(survey.plan(), number);
        assert_eq!(read, (ShardState::Protected, None));
        handed(&mut survey, report);
        acted(&mut cell, survey);
    }
    assert_eq!(cell.shard(number), *record, "the loop keeps the record");
    assert_eq!(unreleased_of(&cell), 1, "the transfer has yet to commit");
    move_to_standby(&cell, number);
    let moved = |owned: &mut VolumeEntry| {
        if owned.shard == record.shard {
            lineage(owned);
        }
    };
    for round in 0..60 {
        let named = cell.shard(number).standby;
        turn_as(&mut cell, moved);
        if let Some(standby) = named {
            assert!(cell.volume(number).enrolled(standby).is_some());
            assert_eq!(cell.zone.gate().unwrap().halt(), None);
            // `Gate::abandoned` skips a spent row, and a transfer abandoned behind its record's move reads spent.
            let handed = cell.zone.handover().unwrap();
            assert_eq!(handed.abandoned(), [], "the gate abandoned the transfer");
            assert_eq!(handed.replaced(), [], "a retry replaced the transfer");
            let gate = cell.zone.gate().unwrap();
            let unreleased: Vec<_> = gate.unreleased().map(|action| action.id).collect();
            let copy = Command::Handoff {
                id,
                shard: record.shard,
                generation: record.generation,
                attempts: record.attempts,
            };
            assert_eq!(answered_from_receipt(&mut cell, copy, moved), id);
            cell.clean();
            return (round, unreleased);
        }
        assert_eq!(unreleased_of(&cell), 1, "round {round}: no standby named");
    }
    panic!("the loop names no standby within 60 rounds");
}

/// The loop's gate releases a planned transfer on a report that the production duties and agent wrote. The duties
/// withdraw a tenure for the plan and publish its exit, the agent seals that status and the production reader
/// decodes it, so the case sets neither the entry's cause nor its exit. The gate reads the report in the owner's
/// place, over the record the request was sealed for. The slot ends on the first round that reads a standby named
/// behind the target's restart, and the released transfer stays the gate's verified receipt. A transfer's row
/// reads unverified, verified, abandoned or replaced: at that round no action stands unreleased and no row reads
/// abandoned or replaced, and on the next tick the gate answers a copy of the handoff from the row it holds under
/// the operation. A gate that grades the transfer abandoned and spent there sheds its row on the same tick, and
/// refuses the copy for a tenure the record has left.
///
/// The control is the report of a tenure that took the same request and withdrew for a hold with no holder. Its
/// entry reads the same operation `waiting` beside the cause `unheld`, and behind the same steps the transfer of
/// that operation stands unreleased at that round. A gate that takes `waiting` as handled and leaves out the cause
/// releases it there.
#[test]
fn the_loop_s_gate_releases_a_transfer_on_the_owner_s_planned_exit_and_keeps_it_on_a_hold_s_exit() {
    use crate::host::duties::transfer_tests as duties;
    let (record, planned) = duties::withdrawn_for_a_planned_transfer();
    let (held_for, held) = duties::pending_at_a_no_holder_hold();
    assert_eq!(held_for, record, "one record for both requests");
    // The operation the duties' stages seal their one request under.
    let id = gate_tests::operation(1);
    let [planned, held] = [planned, held].map(|status| reported(&record, status));
    let shown = |report: &HostReport| {
        let mut entries = report.entries.iter();
        let own = entries.find(|entry| entry.shard == record.shard);
        own.map(|entry| (entry.tenure, entry.exit, entry.withdrawal))
    };
    let epoch = crate::net::ownership::ActivatedEpoch::new(2 * record.attempts);
    let tenure = Some((record.generation, epoch.unwrap()));
    let exit = |status| gate_tests::exit(id, status);
    let (withdrawn, waiting) = (exit(ExitStatus::Withdrawn), exit(ExitStatus::Waiting));
    let (plan, hold) = (Some(Withdrawal::Planned), Some(Withdrawal::Unheld));
    assert_eq!(shown(&planned), Some((tenure, withdrawn, plan)));
    assert_eq!(shown(&held), Some((tenure, waiting, hold)));
    let (round, unreleased) = unreleased_behind(&record, id, &planned);
    assert_eq!(unreleased, [], "the planned exit ends the slot");
    assert_eq!(
        unreleased_behind(&record, id, &held),
        (round, vec![id]),
        "the hold's exit keeps the slot at the round where the planned one ends it"
    );
}

#[test]
fn an_exit_the_owner_reports_ended_for_the_operation_stops_the_resend() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.world.deliveries.push_back(Delivery::Unknown);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    assert_eq!(zone.requests().len(), 1);
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    zone.exit_status = ExitStatus::Exited;
    for _ in 0..6 {
        zone.step();
    }
    assert_eq!(zone.requests().len(), 1);
    assert_eq!(zone.unreleased(), 1);
}

#[test]
fn an_ended_exit_stops_the_resend_at_the_admitted_tenure_alone() {
    use crate::failover::report::{ENTRY_10, form_tests::sealed_as};
    for (later, above, copies) in [(0, 0, 1), (0, 1, 4), (1, 0, 4)] {
        let mut zone = Zone::new();
        zone.open(100);
        zone.rebuild(Vec::new());
        zone.fixture.world.deliveries.push_back(Delivery::Unknown);
        zone.fixture.zone.command(zone.handoff(7)).unwrap();
        zone.step();
        zone.step();
        assert_eq!(zone.requests().len(), 1);
        zone.silent.push(OWNER);
        let record = zone.record();
        let epoch = (record.attempts + above) * 2;
        let ended = crate::failover::report::EndedExit {
            exit: Exit {
                operation: ExitOperation::new([7; 16]).unwrap(),
                status: ExitStatus::Restarting(Restart::TransferUnknown),
            },
            tenure: (
                crate::net::ownership::ShardGeneration::new(record.generation.get() + later)
                    .unwrap(),
                crate::net::ownership::ActivatedEpoch::new(epoch).unwrap(),
            ),
            withdrawal: Some(Withdrawal::Planned),
        };
        let entry = VolumeEntry {
            ended_exit: Some(ended),
            ..zone.owner_entry()
        };
        for round in 1..=6 {
            zone.publish();
            let writer = (host(OWNER), &host_key(OWNER), [0xEE; 16]);
            let mut state = super::observe::host_state();
            state.build.digest = zone.fixture.digests.get(&OWNER).copied();
            let slot = (round, u64::MAX / 2 + round);
            let sealed = sealed_as::<ENTRY_10>(10, writer, &state, &[entry], slot);
            zone.fixture.world.reports.insert(host(OWNER), sealed);
            zone.surveyed();
        }
        assert_eq!(
            zone.requests().len(),
            copies,
            "{later} generations and {above} attempts above the admitted tenure"
        );
        assert_eq!(zone.unreleased(), 1);
    }
}

#[test]
fn a_transfer_whose_target_the_record_no_longer_names_holds_the_shard_over_an_ended_exit_of_its_tenure()
 {
    use crate::failover::report::{ENTRY_10, form_tests::sealed_as};
    use std::collections::BTreeSet;
    let rows = [
        (0, 0, ExitStatus::Waiting, true),
        (0, 1, ExitStatus::Waiting, false),
        (1, 0, ExitStatus::Waiting, false),
        (0, 0, ExitStatus::Exited, false),
    ];
    for (later, above, status, holds) in rows {
        let mut zone = Zone::new();
        zone.open(100);
        zone.rebuild(Vec::new());
        zone.fixture.zone.command(zone.handoff(7)).unwrap();
        zone.step();
        assert_eq!(zone.unreleased(), 1);
        let record = zone.record();
        super::survey::designate_attached(&mut zone.fixture, 1, host(BYSTANDER));
        assert_eq!(zone.record().standby, Some(host(BYSTANDER)));
        let survey = zone.step();
        assert_eq!(held_on(&zone, &survey), BTreeSet::new());
        zone.silent.push(OWNER);
        let epoch = (record.attempts + above) * 2;
        let ended = crate::failover::report::EndedExit {
            exit: Exit {
                operation: ExitOperation::new([7; 16]).unwrap(),
                status,
            },
            tenure: (
                crate::net::ownership::ShardGeneration::new(record.generation.get() + later)
                    .unwrap(),
                crate::net::ownership::ActivatedEpoch::new(epoch).unwrap(),
            ),
            withdrawal: Some(Withdrawal::Planned),
        };
        let entry = VolumeEntry {
            ended_exit: Some(ended),
            ..zone.owner_entry()
        };
        assert_eq!(entry.exit, None);
        zone.publish();
        let writer = (host(OWNER), &host_key(OWNER), [0xEE; 16]);
        let state = super::observe::host_state();
        let sealed = sealed_as::<ENTRY_10>(10, writer, &state, &[entry], (1, u64::MAX / 2 + 1));
        zone.fixture.world.reports.insert(host(OWNER), sealed);
        let survey = zone.surveyed();
        let held = match holds {
            true => BTreeSet::from([record.shard]),
            false => BTreeSet::new(),
        };
        assert_eq!(
            held_on(&zone, &survey),
            held,
            "{status:?}, {later} generations and {above} attempts above the admitted tenure"
        );
    }
}

#[test]
fn a_retired_host_that_stops_reporting_holds_no_handoff() {
    let mut zone = Zone::built(true, |listing| {
        listing.hosts[BYSTANDER as usize - 1].state = DirectoryState::Retired;
    });
    zone.silent.push(BYSTANDER);
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let admitted = zone.fixture.zone.deployed().unwrap();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    zone.step();
    assert_eq!(zone.requests().len(), 1);
}

/// The first decision the gate gives a handoff commanded after `fault` and `ticks` further ticks.
fn refused(fault: impl FnOnce(&mut Zone), ticks: usize) -> Decision {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    fault(&mut zone);
    for _ in 0..ticks {
        zone.step();
    }
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!(zone.requests().len(), 0);
    zone.fixture.zone.deployed().unwrap().decisions[0]
}

#[test]
fn each_survey_input_of_the_gate_refuses_a_handoff_at_the_wiring() {
    assert_eq!(
        refused(|zone| zone.fixture.world.faults.instances = true, 0),
        Decision::Refused(Reason::ControlPlane),
        "a failed instance listing"
    );
    assert_eq!(
        refused(|zone| zone.fixture.world.faults.volumes = true, 0),
        Decision::Refused(Reason::ControlPlane),
        "a failed volume listing"
    );
    assert_eq!(
        refused(|zone| zone.silent.extend([1, TARGET, BYSTANDER]), 8),
        Decision::Refused(Reason::Hosts),
        "the zone host hold"
    );
    assert_eq!(
        refused(
            |zone| {
                zone.fixture.suspects.insert(BYSTANDER, 1);
            },
            0
        ),
        Decision::Refused(Reason::Hosts),
        "a host that suspects itself"
    );
    assert_eq!(
        refused(|zone| zone.hold(true), 0),
        Decision::Refused(Reason::OperatorHold),
        "the operator's hold of the directory the tick admitted"
    );
    assert_eq!(
        refused(|zone| zone.silent.push(OWNER), 4),
        Decision::Refused(Reason::Stale),
        "an owner whose last report is older than the fresh window"
    );
}

#[test]
fn a_store_regression_alarm_of_the_loop_s_client_halts_the_gate_while_an_action_is_unreleased() {
    use crate::storage::store::sim::Arm;
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    assert_eq!(zone.unreleased(), 1);
    zone.publish();
    zone.fixture.store.schedule(Arm::Pass);
    zone.fixture.store.schedule(Arm::StaleCurrentRead);
    zone.surveyed();
    let halted = (State::Halted, Some(Reason::StoreRegression));
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!((outcome.state, outcome.reason), halted);
    zone.publish();
    let next = zone.surveyed();
    assert_eq!(gate_pair(&next), Some(halted));
    assert_eq!(zone.requests().len(), 1);
}

#[test]
fn a_restarted_loop_s_warm_up_refuses_a_handoff() {
    use crate::storage::store::sim::AsReconciler;
    let mut zone = Zone::new();
    let recording = super::world::Recording {
        inner: AsReconciler(zone.fixture.store.clone()),
        log: zone.fixture.world.log.clone(),
    };
    let client = Client::open(recording, MemLog::default()).unwrap();
    let reconciler = crate::failover::reconcile::Reconciler::new(client);
    zone.fixture.zone =
        crate::failover::zone_loop::ZoneLoop::new(reconciler, super::config::bounds());
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let survey = zone.step();
    assert!(survey.status().holds.warm_up);
    let refused = zone.fixture.zone.deployed().unwrap();
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Rebuilding)]);
    assert_eq!(zone.requests().len(), 0);
}

#[test]
fn a_designation_the_loop_plans_this_tick_refuses_a_handoff_of_its_shard() {
    let mut cell = Actuated::new(6, 1);
    let gate = StandbyGate::qualified();
    let opened = cell.zone.open_served(&gate, gate_bounds(), deadline(), 100);
    assert_eq!(opened, Ok(()));
    assert_eq!(
        cell.zone
            .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us),
        Some(Ok(()))
    );
    let survey = cell.planned(|step| matches!(step, Step::Designate { .. }));
    let record = cell.shard(1);
    assert_eq!(record.standby, None);
    let handoff = Command::Handoff {
        id: ExitOperation::new([7; 16]).unwrap(),
        shard: record.shard,
        generation: record.generation,
        attempts: record.attempts,
    };
    cell.zone.command(handoff).unwrap();
    cell.actuate(&survey);
    assert!(cell.shard(1).standby.is_some());
    let refused = cell.zone.deployed().unwrap();
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Enrolling)]);
}

#[test]
fn an_unreleased_transfer_holds_its_shard_only_at_its_admitted_tenure() {
    use std::collections::BTreeSet;
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    assert_eq!(held(&mut zone), BTreeSet::new(), "no action is unreleased");
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!(zone.unreleased(), 1);
    let shard = zone.record().shard;
    assert_eq!(held(&mut zone), BTreeSet::from([shard]));
    let mut client = Client::open(zone.fixture.store.clone(), MemLog::default()).unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
    client.bump(&read).unwrap();
    assert_eq!(
        held(&mut zone),
        BTreeSet::new(),
        "the owner's own restart moved the record off the admitted tenure"
    );
    assert_eq!(zone.unreleased(), 1);
}

/// The shards the deploy phase holds on the survey of one further tick.
fn held(zone: &mut Zone) -> std::collections::BTreeSet<crate::net::ownership::Shard> {
    let survey = zone.step();
    let deploy = zone.fixture.zone.deploy.as_ref();
    let held =
        crate::failover::zone_loop::deploy::held(deploy, survey.observation(), survey.silent());
    held.into_keys().collect()
}

#[test]
fn the_phase_tracks_a_delivery_only_while_its_action_is_unreleased() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let tracked = |zone: &Zone| zone.fixture.zone.deploy.as_ref().unwrap().tracked();
    assert_eq!(tracked(&zone), 0);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!((zone.unreleased(), tracked(&zone)), (1, 0));
    zone.step();
    assert_eq!((zone.unreleased(), tracked(&zone)), (1, 1));
    let id = ExitOperation::new([7; 16]).unwrap();
    zone.fixture.zone.command(Command::Abandon { id }).unwrap();
    zone.step();
    assert_eq!((zone.unreleased(), tracked(&zone)), (0, 1));
    zone.resume_in_place(cancel_identity(id));
    zone.step();
    assert_eq!((zone.unreleased(), tracked(&zone)), (0, 0));
}

#[test]
fn a_replacement_that_names_a_standby_this_tick_refuses_a_handoff() {
    use crate::failover::retire::Target;
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    let record = zone.record();
    let stale = ShardRecord {
        attempts: record.attempts - 1,
        ..record
    };
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.publish();
    let directory = Ok(zone.fixture.directory());
    let mut survey = (zone.fixture.zone).survey(directory, &mut zone.fixture.world, zone.now_us);
    survey.edit().plan.steps.push(Step::Replace {
        shard: record.shard,
        target: Target::of(&stale),
        host: Some(host(1)),
    });
    let before = zone.fixture.commits();
    zone.actuated(survey);
    assert_eq!(zone.fixture.commits(), before);
    let refused = zone.fixture.zone.deployed().unwrap();
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Enrolling)]);
    assert_eq!(zone.requests().len(), 0);
}

#[test]
fn a_marked_single_reach_replacement_that_names_a_host_refuses_a_handoff() {
    use crate::failover::loss::{JudgedTenure, Phase, Receipt, Request};
    use crate::failover::records::Reach;
    use crate::failover::retire::Target;
    for marked in [true, false] {
        let mut zone = Zone::new();
        zone.open(100);
        zone.rebuild(Vec::new());
        zone.step();
        let record = zone.record();
        let stale = ShardRecord {
            attempts: record.attempts - 1,
            ..record
        };
        zone.fixture.zone.command(zone.handoff(7)).unwrap();
        zone.publish();
        let directory = Ok(zone.fixture.directory());
        let world = &mut zone.fixture.world;
        let mut survey = zone.fixture.zone.survey(directory, world, zone.now_us);
        let edit = survey.edit();
        edit.plan.steps.push(Step::Replace {
            shard: record.shard,
            target: Target::of(&stale),
            host: Some(host(1)),
        });
        let view = edit.observation.zone.as_mut().unwrap();
        let read = view.shards[0].records.as_mut().unwrap().as_mut().unwrap();
        read.record.reach = Reach::Instance;
        read.record.standby = None;
        let mark = match marked {
            true => read.record,
            false => stale,
        };
        let next = record.generation.get() + 1;
        read.receipt = Some(Receipt {
            request: Request {
                namespace: record.namespace,
                shard: record.shard,
                generation: crate::net::ownership::ShardGeneration::new(next).unwrap(),
            },
            phase: Phase::Issued,
            judged: Some(JudgedTenure::of(&mark)),
            ..crate::failover::loss::tests::receipt()
        });
        zone.actuated(survey);
        let decisions = &zone.fixture.zone.deployed().unwrap().decisions;
        let refused = decisions[..] == [Decision::Refused(Reason::Enrolling)];
        assert_eq!(refused, marked, "{decisions:?}");
    }
}

/// A `Replace` step that names no host is no designation, as the plan gives a created receipt whose listing
/// refuses its layout: the survey that carries it admits the handoff, and the loop delivers the request.
#[test]
fn a_replacement_step_that_names_no_host_admits_and_delivers_a_handoff() {
    use crate::failover::retire::Target;
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    let record = zone.record();
    let stale = ShardRecord {
        attempts: record.attempts - 1,
        ..record
    };
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.publish();
    let directory = Ok(zone.fixture.directory());
    let mut survey = (zone.fixture.zone).survey(directory, &mut zone.fixture.world, zone.now_us);
    survey.edit().plan.steps.push(Step::Replace {
        shard: record.shard,
        target: Target::of(&stale),
        host: None,
    });
    zone.actuated(survey);
    let admitted = zone.fixture.zone.deployed().unwrap().clone();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    for _ in 0..2 {
        zone.step();
    }
    assert_eq!((zone.unreleased(), zone.requests().len()), (1, 1));
}

#[test]
fn a_census_slot_of_a_listed_shard_with_no_record_refuses_a_handoff() {
    use crate::failover::retire::Target;
    use crate::failover::standbys::Entry;
    use crate::storage::store::sim::AsReconciler;
    let second = super::directory::shard_entry(2);
    let mut zone = Zone::built(true, |listing| listing.shards.push(second));
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let admitted = zone.fixture.zone.deployed().unwrap().clone();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "an absent record with no census slot holds nothing: {admitted:?}"
    );
    let id = ExitOperation::new([7; 16]).unwrap();
    zone.fixture.zone.command(Command::Abandon { id }).unwrap();
    zone.step();
    let unstarted = ShardRecord {
        shard: second.shard,
        ..zone.record()
    };
    let slot = Entry {
        target: Target::of(&unstarted),
        host: host(1),
    };
    let census = crate::failover::standbys::tests::listing(ZONE, second.shard, slot);
    let open = Client::open(AsReconciler(zone.fixture.store.clone()), MemLog::default());
    open.unwrap().create(Key::Standbys(ZONE), census).unwrap();
    zone.fixture.zone.command(zone.handoff(8)).unwrap();
    let survey = zone.step();
    assert!(survey.observation().complete.store);
    let refused = zone.fixture.zone.deployed().unwrap();
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Store)]);
}

/// One tick whose zone view, census and shard records read while the lookup of a listed stray volume's record
/// fails, after `queue` runs on the zone; the tick before it reads clean.
fn failed_lookup(zone: &mut Zone, queue: impl FnOnce(&mut Zone)) -> Survey {
    use crate::storage::store::sim::Arm;
    let stray = crate::failover::records::VolumeId::new("vol-0e").unwrap();
    zone.fixture.world.volume(stray, super::observe::error());
    zone.step();
    zone.fixture.world.log.borrow_mut().clear();
    let idle = zone.step();
    assert_eq!(gate_pair(&idle), Some((State::Idle, Some(Reason::NoWave))));
    let events = zone.fixture.world.events();
    let reads = events.iter().filter_map(|event| match event {
        super::world::Event::Read(key) => Some(*key),
        _ => None,
    });
    let at = reads
        .into_iter()
        .position(|key| key == Key::Volume(stray))
        .expect("the survey looks the listed volume's record up");
    queue(zone);
    zone.publish();
    for _ in 0..at {
        zone.fixture.store.schedule(Arm::Pass);
    }
    zone.fixture.store.schedule(Arm::Unavailable);
    let failed = zone.surveyed();
    let view = failed.observation().zone.as_ref().unwrap();
    assert!(view.census.is_ok() && view.shards.iter().all(|shard| shard.records.is_ok()));
    assert!(!failed.observation().complete.store);
    failed
}

#[test]
fn a_failed_volume_record_lookup_publishes_a_store_hold_over_the_last_phase_s_state() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let failed = failed_lookup(&mut zone, |_| {});
    assert_eq!(gate_pair(&failed), Some((State::Held, Some(Reason::Store))));
}

#[test]
fn a_tick_whose_zone_view_reads_beside_a_failed_store_read_decides_its_commands_under_the_store_hold()
 {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let failed = failed_lookup(&mut zone, |zone| {
        zone.fixture.zone.command(zone.handoff(7)).unwrap();
    });
    assert_eq!(gate_pair(&failed), Some((State::Held, Some(Reason::Store))));
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!(outcome.decisions, [Decision::Refused(Reason::Store)]);
    assert_eq!(
        (outcome.state, outcome.reason),
        (State::Held, Some(Reason::Store))
    );
    assert_eq!(zone.unreleased(), 0);
    zone.step();
    let next = zone.fixture.zone.deployed().unwrap();
    assert!(
        next.decisions.is_empty(),
        "the refused command left the queue"
    );
    assert_eq!(zone.requests().len(), 0);
}

impl Zone {
    /// A zone whose directory lists host `retired` retired from the loop's first survey, and whose host `retired`
    /// publishes no report at any time.
    fn with_retired(retired: u64) -> Self {
        let mut fixture = roomy_fixture(4, 1);
        let listing = fixture.listing.as_mut().unwrap();
        for entry in &mut listing.hosts {
            entry.placement.color = Color(u16::from(entry.host.get() % 2 == 1));
        }
        listing.hosts[retired as usize - 1].state = DirectoryState::Retired;
        for step in 0..12 {
            for number in (1..=fixture.hosts).filter(|number| *number != retired) {
                fixture.publish(number, &[]);
            }
            let directory = Ok(fixture.directory());
            (fixture.zone).survey(directory, &mut fixture.world, START + step * 10 * S);
        }
        designate_all(&mut fixture);
        let mut zone = Self {
            fixture,
            now_us: START + 200 * S,
            silent: vec![retired],
            exit: None,
            exit_status: ExitStatus::Received,
            unlisted: false,
            bystander: None,
            sibling: None,
            serving: Serving::Serving,
            nominates: None,
        };
        for _ in 0..3 {
            zone.step();
        }
        zone
    }

    fn report_of(survey: &Survey, number: u64) -> Option<&crate::failover::report::HostReport> {
        (survey.observation().zone.as_ref().unwrap().hosts.iter())
            .find(|view| view.entry.host == host(number))
            .unwrap()
            .report
            .as_deref()
    }
}

#[test]
fn a_host_retired_from_the_loop_s_first_survey_that_publishes_no_report_holds_no_handoff() {
    let mut zone = Zone::with_retired(BYSTANDER);
    assert!(
        !zone.fixture.world.reports.contains_key(&host(BYSTANDER)),
        "the retired host published a report"
    );
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let survey = zone.step();
    assert!(Zone::report_of(&survey, BYSTANDER).is_none());
    assert!(!survey.status().holds.warm_up);
    let admitted = zone.fixture.zone.deployed().unwrap();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    zone.step();
    assert_eq!(zone.requests().len(), 1);
}

#[test]
fn a_host_whose_report_names_a_self_suspicion_dwell_of_zero_holds_no_handoff() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    zone.fixture.suspects.insert(BYSTANDER, 0);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let survey = zone.step();
    let dwell =
        Zone::report_of(&survey, BYSTANDER).map(|report| report.host.detector.self_suspect_us);
    assert_eq!(dwell, Some(Some(0)));
    let admitted = zone.fixture.zone.deployed().unwrap();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    zone.step();
    assert_eq!(zone.requests().len(), 1);
}

#[test]
fn an_unknown_delivery_is_not_resent_once_the_record_leaves_the_admitted_tenure() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.world.deliveries.push_back(Delivery::Unknown);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    assert_eq!(zone.requests().len(), 1);
    let mut client = Client::open(zone.fixture.store.clone(), MemLog::default()).unwrap();
    let held = client
        .read::<ShardRecord>(Key::Shard(record_shard()))
        .unwrap();
    let renamed = ShardRecord {
        owner: host(TARGET),
        standby: None,
        ..*held.value()
    };
    assert!(
        client.replace(&held, renamed).is_err(),
        "the store admitted another owner at an unchanged tenure"
    );
    let held = client
        .read::<ShardRecord>(Key::Shard(record_shard()))
        .unwrap();
    client.bump(&held).unwrap();
    let mut states = Vec::new();
    for _ in 0..6 {
        zone.step();
        let outcome = zone.fixture.zone.deployed().unwrap();
        states.push((outcome.state, outcome.reason));
    }
    assert_eq!(zone.requests().len(), 1, "{states:?}");
    assert_eq!(zone.unreleased(), 1);
    assert!(
        states.iter().all(|(state, _)| *state != State::Halted),
        "{states:?}"
    );
}

#[test]
fn an_unreleased_transfer_whose_owner_and_target_both_read_lost_holds_no_shard() {
    use std::collections::BTreeSet;
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let record = zone.record();
    let survey = read_lost(&mut zone, TARGET);
    assert_eq!(
        held_on(&zone, &survey),
        BTreeSet::new(),
        "a live owner that reports no exit of the transfer leaves its shard to the plan"
    );
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    let survey = zone.step();
    assert_eq!(
        held_on(&zone, &survey),
        BTreeSet::from([record.shard]),
        "a live owner's transfer holds its shard while the owner reports its exit and its target reads lost"
    );
    zone.exit = None;
    let survey = zone.step();
    assert_eq!(held_on(&zone, &survey), BTreeSet::new());
    zone.silent.push(OWNER);
    let owner_of = |survey: &Survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        let mut hosts = view.hosts.iter();
        hosts.find(|view| view.entry.host == host(OWNER)).cloned()
    };
    let unknown = crate::failover::zone_loop::evidence::HostEvidence::Unknown;
    let unread = (0..12)
        .map(|_| zone.step())
        .find(|survey| owner_of(survey).unwrap().verdict == unknown)
        .expect("the silent owner reads unknown");
    let last = owner_of(&unread)
        .unwrap()
        .report
        .expect("the owner's last report");
    assert!(last.entries.iter().all(|entry| entry.exit.is_none()));
    assert_eq!(
        held_on(&zone, &unread),
        BTreeSet::from([record.shard]),
        "the last report of an owner that reads unknown cannot show what it took since"
    );
    zone.silent.retain(|&number| number != OWNER);
    zone.step();
    let survey = read_lost(&mut zone, OWNER);
    let standing = zone.record();
    assert_eq!(
        (standing.owner, standing.generation, standing.attempts),
        (record.owner, record.generation, record.attempts),
        "the record stays at the admitted tenure"
    );
    assert_eq!(standing.standby, Some(host(TARGET)));
    assert_eq!(zone.unreleased(), 1, "the transfer stays in flight");
    assert_eq!(
        held_on(&zone, &survey),
        BTreeSet::new(),
        "with its owner and its named standby lost, the shard takes the steps of its fresh takeover"
    );
}

/// The first survey, of at most twelve, that reads terminated and silent host `number` lost.
fn read_lost(zone: &mut Zone, number: u64) -> Survey {
    use crate::failover::zone_loop::evidence::HostEvidence;
    zone.instance_state(number, InstanceState::Terminated);
    zone.silent.push(number);
    (0..12)
        .map(|_| zone.step())
        .find(|survey| {
            let view = survey.observation().zone.as_ref().unwrap();
            let found = view
                .hosts
                .iter()
                .find(|view| view.entry.host == host(number));
            found.unwrap().verdict == HostEvidence::Lost
        })
        .expect("the terminated host reads lost")
}

/// The shards the deploy phase holds on `survey`.
fn held_on(
    zone: &Zone,
    survey: &Survey,
) -> std::collections::BTreeSet<crate::net::ownership::Shard> {
    let deploy = zone.fixture.zone.deploy.as_ref();
    let held =
        crate::failover::zone_loop::deploy::held(deploy, survey.observation(), survey.silent());
    held.into_keys().collect()
}

/// A transfer's target that holds a live attach of the active volume with no enrolled pair cannot take over, so
/// once the owner reads lost the shard needs a fresh host and the transfer holds it no longer; under a live owner
/// the transfer holds it.
#[test]
fn an_unreleased_transfer_whose_owner_reads_lost_beside_an_unenrolled_target_holds_no_shard() {
    use std::collections::BTreeSet;
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!(zone.unreleased(), 1);
    let record = zone.record();
    // The target's attach ends, its pair goes with it, and the target attaches again: a live attach with no pair.
    let mut client = Client::open(zone.fixture.store.clone(), MemLog::default()).unwrap();
    let read = client
        .read::<VolumeRecord>(Key::Volume(record.active))
        .unwrap();
    let mut ended = read.value().clone();
    let seq = ended.live(host(TARGET)).unwrap();
    let entry = ended.events.iter_mut().find(|event| event.seq == seq);
    let era = {
        let entry = entry.unwrap();
        entry.kind = crate::failover::records::EventKind::Ended;
        entry.era
    };
    let read = client.replace(&read, ended).unwrap();
    let mut dropped = read.value().clone();
    dropped.pairs.retain(|pair| pair.host != host(TARGET));
    let read = client.replace(&read, dropped).unwrap();
    let mut again = read.value().clone();
    again
        .push(
            crate::failover::records::EventKind::Attach,
            host(TARGET),
            era,
        )
        .unwrap();
    client.replace(&read, again).unwrap();
    let survey = zone.step();
    assert_eq!(
        held_on(&zone, &survey),
        BTreeSet::new(),
        "a live owner that reports no exit of the transfer leaves its shard to the plan"
    );
    for _ in 0..12 {
        zone.step();
    }
    let census = super::actuate::census_of(&zone.fixture.store).unwrap();
    let reserved = census.slot(record.shard).map(|slot| slot.host);
    assert_eq!(
        reserved,
        Some(host(TARGET)),
        "the live, unenrolled target stays the one host the plan reserves"
    );
    assert_eq!(zone.record().standby, Some(host(TARGET)));
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    let survey = zone.step();
    assert_eq!(
        held_on(&zone, &survey),
        BTreeSet::from([record.shard]),
        "a live owner's transfer holds its shard while the owner reports its exit and its target's pair is unenrolled"
    );
    let survey = read_lost(&mut zone, OWNER);
    let standing = zone.record();
    assert_eq!(
        (standing.owner, standing.generation, standing.attempts),
        (record.owner, record.generation, record.attempts),
        "the record stays at the admitted tenure"
    );
    assert_eq!(standing.standby, Some(host(TARGET)));
    let active = &crate::failover::zone_loop::actuate::records(
        survey.observation().zone.as_ref().unwrap(),
        record.shard,
    )
    .unwrap()
    .active;
    assert!(active.live(host(TARGET)).is_some() && active.enrolled(host(TARGET)).is_none());
    assert_eq!(zone.unreleased(), 1, "the transfer stays in flight");
    assert_eq!(
        held_on(&zone, &survey),
        BTreeSet::new(),
        "with its owner lost and its named standby's pair unenrolled, the shard takes the steps of its fresh takeover"
    );
}

#[test]
fn a_request_leaves_only_on_a_tick_after_the_one_whose_outcome_returned_its_admission() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let admitted = zone.fixture.zone.deployed().unwrap().admitted.clone();
    assert_eq!(admitted.len(), 1);
    assert_eq!(
        zone.fixture.world.requests.len(),
        0,
        "the tick that admits an action delivers no request of it, so its caller can log the admission first"
    );
    zone.step();
    let requests = zone.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].operation, admitted[0].id);
    assert_eq!(requests[0].sequence, Sequence::of(100, 1));
}

#[test]
fn a_successor_that_rebuilds_from_a_log_without_the_last_admission_finds_no_request_of_it_delivered()
 {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!(zone.unreleased(), 1);
    // The caller stopped before it logged the admission, so its successor rebuilds from the earlier, empty log.
    zone.open(200);
    zone.rebuild(Vec::new());
    for _ in 0..4 {
        zone.step();
    }
    assert_eq!(zone.unreleased(), 0);
    assert_eq!(
        zone.fixture.world.requests.len(),
        0,
        "an admission the log does not hold reached no host, so the successor's flight count misses no request"
    );
}

#[test]
fn an_open_is_refused_unless_a_resend_of_a_copy_sent_one_tick_after_its_admission_fits_the_progress_bound()
 {
    let mut zone = Zone::new();
    let gate = StandbyGate::qualified();
    let progress =
        |progress_us| Bounds::new(1, 1, 10 * S, progress_us, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    // An admission at T sends its first copy at T + 10 s, and the resend interval of this loop is 20 s.
    let refused = (zone.fixture.zone).open_served(&gate, progress(40 * S - 2), deadline(), 100);
    assert_eq!(
        refused,
        Err(crate::failover::zone_loop::deploy::OpenRefusal::RetryWindow)
    );
    let opened = (zone.fixture.zone).open_served(&gate, progress(40 * S - 1), deadline(), 100);
    assert_eq!(opened, Ok(()));
    zone.rebuild(Vec::new());
    zone.fixture.world.deliveries.push_back(Delivery::Unknown);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let mut ticks = Vec::new();
    for _ in 0..6 {
        zone.step();
        let halted = zone.fixture.zone.deployed().unwrap().state == State::Halted;
        ticks.push((zone.requests().len(), halted));
    }
    assert_eq!(
        ticks,
        [
            (0, false),
            (1, false),
            (1, false),
            (2, false),
            (2, false),
            (2, true)
        ],
        "the resend leaves 20 s behind the first copy, and the gate halts on the first tick more than 40 s less a \
         microsecond behind that copy"
    );
}

#[test]
fn an_open_is_refused_unless_a_resend_of_a_copy_that_returns_at_the_end_of_its_tick_fits_the_progress_bound()
 {
    let mut zone = Zone::new();
    let gate = StandbyGate::qualified();
    let progress =
        |progress_us| Bounds::new(1, 1, 10 * S, progress_us, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let refused = (zone.fixture.zone).open_served(&gate, progress(40 * S - 2), deadline(), 100);
    assert_eq!(refused, Err(OpenRefusal::RetryWindow));
    let opened = (zone.fixture.zone).open_served(&gate, progress(40 * S - 1), deadline(), 100);
    assert_eq!(opened, Ok(()));
    zone.rebuild(Vec::new());
    zone.fixture.world.deliveries.push_back(Delivery::Unknown);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let mut ticks = Vec::new();
    for tick in 0..6 {
        zone.publish();
        let survey = zone.survey();
        let late = zone.now_us + 10 * S - 1;
        let entry = if tick == 4 { late } else { zone.now_us };
        one_gate_answer(&zone.fixture.zone, &survey, entry);
        let clock = Stalled::new(entry, Some(late));
        let world = &mut zone.fixture.world;
        (zone.fixture.zone)
            .actuate(&gate, &survey, clock, world)
            .unwrap();
        zone.now_us += 10 * S;
        let halted = zone.fixture.zone.deployed().unwrap().state == State::Halted;
        ticks.push((zone.requests().len(), halted));
    }
    let resent = [
        (0, false),
        (1, false),
        (1, false),
        (1, false),
        (2, false),
        (2, true),
    ];
    assert_eq!(
        ticks, resent,
        "the resend leaves 40 s less a microsecond behind the first copy's entry, and the gate halts on the next tick"
    );
}

#[test]
fn a_copy_whose_return_reading_fails_is_resent_one_interval_behind_its_send() {
    let mut zone = Zone::new();
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(1, 1, 10 * S, 40 * S - 1, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let opened = (zone.fixture.zone).open_served(&gate, bounds, deadline(), 100);
    assert_eq!(opened, Ok(()));
    zone.rebuild(Vec::new());
    zone.fixture.world.deliveries.push_back(Delivery::Unknown);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.publish();
    let survey = zone.survey();
    one_gate_answer(&zone.fixture.zone, &survey, zone.now_us);
    let clock = Stalled::scripted(zone.now_us, vec![Some(zone.now_us), None], None);
    let world = &mut zone.fixture.world;
    (zone.fixture.zone)
        .actuate(&gate, &survey, clock, world)
        .unwrap();
    assert_eq!(zone.requests().len(), 1);
    zone.now_us += 30 * S;
    zone.step();
    let halted = zone.fixture.zone.deployed().unwrap().state == State::Halted;
    assert_eq!((zone.requests().len(), halted), (2, false));
}

impl Zone {
    /// A zone of eight hosts and two shards whose loop holds one enrollment unit: shard 1 of host `OWNER` names
    /// host 7 standby and shard 2 of host 3 names host 8, each with a live attach and an enrolled pair.
    fn two_shards() -> Self {
        let mut fixture = roomy_fixture(8, 2);
        let mut config = super::config::config_of(8);
        config.enroll_inflight_max = 1;
        fixture.zone.bounds = config.validate().unwrap();
        warm(&mut fixture, 12);
        super::survey::designate_attached(&mut fixture, 1, host(7));
        super::survey::designate_attached(&mut fixture, 2, host(8));
        let mut zone = Self {
            fixture,
            now_us: START + 200 * S,
            silent: Vec::new(),
            exit: None,
            exit_status: ExitStatus::Received,
            unlisted: false,
            bystander: None,
            sibling: None,
            serving: Serving::Serving,
            nominates: None,
        };
        for _ in 0..3 {
            zone.step();
        }
        zone
    }
}

#[test]
fn a_withheld_transfer_s_shard_takes_no_enrollment_unit_from_another_shard_s_replacement() {
    let mut zone = Zone::two_shards();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!(zone.unreleased(), 1);
    zone.exit = Some(ExitOperation::new([7; 16]).unwrap());
    // Shard 1's standby is lost one tick before shard 2's, so shard 1 leads the enrollment queue on every tick.
    zone.instance_state(7, InstanceState::Terminated);
    zone.silent.push(7);
    zone.step();
    zone.instance_state(8, InstanceState::Terminated);
    zone.silent.push(8);
    let other = crate::net::ownership::Shard::new(2).unwrap();
    let mut reserved = Vec::new();
    for _ in 0..30 {
        let survey = zone.step();
        assert_eq!(
            census_steps(&survey),
            0,
            "the transfer's shard stays withheld"
        );
        let reserves = |step: &&Step| matches!(step, Step::Reserve { .. }) && step.shard() == other;
        reserved.push(survey.plan().steps.iter().filter(reserves).count());
    }
    assert_eq!(zone.unreleased(), 1, "the transfer stays in flight");
    assert!(
        reserved.iter().sum::<usize>() > 0,
        "shard 2's replacement takes the one enrollment unit while shard 1's steps are withheld: {reserved:?}"
    );
}

impl Zone {
    fn hold(&mut self, held: bool) {
        let listing = self.fixture.listing.as_mut().unwrap();
        listing.version += 1;
        listing.zone_hold = held;
    }

    fn decided(&mut self, commands: Vec<Command>) -> (usize, Vec<Decision>, State, Option<Reason>) {
        for command in commands {
            self.fixture.zone.phased(command).unwrap();
        }
        self.step();
        let outcome = self.fixture.zone.deployed().unwrap();
        let decisions = outcome.decisions.clone();
        (
            self.requests().len(),
            decisions,
            outcome.state,
            outcome.reason,
        )
    }
}

fn admitted_under_a_short_bound() -> Zone {
    let mut zone = Zone::new();
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(1, 1, 10 * S, 60 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let opened = (zone.fixture.zone).open_served(&gate, bounds, deadline(), 100);
    assert_eq!(opened, Ok(()));
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!((zone.unreleased(), zone.requests().len()), (1, 0));
    zone
}

#[test]
fn a_first_copy_the_operator_s_hold_withholds_leaves_on_the_tick_that_reads_the_hold_clear() {
    let mut zone = admitted_under_a_short_bound();
    zone.hold(true);
    let held = (0, vec![], State::Held, Some(Reason::OperatorHold));
    for _ in 0..3 {
        assert_eq!(zone.decided(Vec::new()), held);
    }
    zone.hold(false);
    assert_eq!(
        zone.decided(Vec::new()),
        (1, vec![], State::Verifying, None)
    );
    assert_eq!(zone.requests()[0].owner, host(OWNER));
}

#[test]
fn a_first_copy_the_operator_s_hold_withholds_past_the_progress_bound_leaves_at_the_clear_with_its_whole_bound()
 {
    let mut zone = admitted_under_a_short_bound();
    zone.fixture.world.deliveries.extend([Delivery::Unknown; 8]);
    zone.hold(true);
    let held = (0, vec![], State::Held, Some(Reason::OperatorHold));
    for tick in 0..20 {
        assert_eq!(
            zone.decided(Vec::new()),
            held,
            "tick {tick}: a bound counted from the admission halts on the seventh tick, 70 s unsent"
        );
    }
    zone.hold(false);
    for sent in [1, 1, 2, 2, 3, 3, 4] {
        assert_eq!(
            zone.decided(Vec::new()),
            (sent, vec![], State::Verifying, None),
            "a copy leaves on the tick that reads the hold clear and each 20 s behind it"
        );
    }
    let halt = Some(Reason::ProgressUnverified);
    let halted = |decisions: Vec<Decision>| (4, decisions, State::Halted, halt);
    assert_eq!(
        zone.decided(Vec::new()),
        halted(vec![]),
        "the first tick more than 60 s behind the first copy"
    );
    let resumed = zone.decided(vec![resumption()]);
    assert_eq!(resumed, halted(vec![Decision::Accepted]), "a resume alone");
    let id = ExitOperation::new([7; 16]).unwrap();
    let freed = zone.decided(vec![Command::Abandon { id }, resumption()]);
    let accepted = vec![Decision::Accepted; 2];
    assert_eq!(freed, (5, accepted, State::Idle, Some(Reason::NoWave)));
    assert_eq!(zone.unreleased(), 0);
    let cancel = zone.requests().last().map(|request| request.operation);
    assert_eq!(cancel, Some(cancel_identity(id)));
    zone.resume_in_place(cancel_identity(id));
    let (sent, decisions, ..) = zone.decided(vec![zone.handoff(8)]);
    assert!(
        matches!(decisions[..], [Decision::Admitted(_)]),
        "{decisions:?}"
    );
    assert_eq!((sent, zone.decided(Vec::new()).0), (5, 6));
}

#[test]
fn a_due_resend_waits_under_the_operator_s_hold_and_leaves_on_the_tick_that_reads_it_clear() {
    for answer in [Delivery::Unknown, Delivery::Delivered] {
        let mut zone = Zone::new();
        zone.open(100);
        zone.rebuild(Vec::new());
        zone.fixture.world.deliveries.extend([answer; 4]);
        zone.fixture.zone.command(zone.handoff(7)).unwrap();
        zone.step();
        assert_eq!(zone.decided(Vec::new()).0, 1, "{answer:?}");
        zone.hold(true);
        let held = (1, vec![], State::Held, Some(Reason::OperatorHold));
        for _ in 0..4 {
            assert_eq!(zone.decided(Vec::new()), held, "{answer:?}");
        }
        zone.hold(false);
        assert_eq!(zone.decided(Vec::new()).0, 2, "{answer:?}");
        let [first, second] = zone.requests()[..] else {
            panic!("two copies: {answer:?}");
        };
        assert_eq!(first.operation, second.operation, "{answer:?}");
        assert!(first.sequence < second.sequence, "{answer:?}");
    }
}

#[test]
fn a_wave_under_the_operator_s_hold_sends_the_owner_no_restart_while_its_standby_s_host_is_lost_inside_the_hold()
 {
    let mut zone = Zone::new();
    for number in 1..=zone.fixture.hosts {
        zone.fixture.digests.insert(number, OLD);
    }
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.step();
    zone.hold(true);
    let held = Some(Reason::OperatorHold);
    let started = zone.decided(vec![zone.start()]);
    assert_eq!(started, (0, vec![Decision::Accepted], State::Held, held));
    zone.instance_state(TARGET, InstanceState::Terminated);
    zone.silent.push(TARGET);
    for _ in 0..8 {
        assert_eq!(zone.decided(Vec::new()), (0, vec![], State::Held, held));
    }
    let survey = zone.survey();
    assert_ne!(state_of(survey.plan(), 1).0, ShardState::Protected);
    assert!(survey.status().holds.operator);
}

#[test]
fn the_status_names_the_operator_s_hold_and_the_zone_host_hold_apart_and_each_alone_once_the_other_clears()
 {
    for operator_first in [true, false] {
        let mut zone = Zone::new();
        zone.open(100);
        zone.rebuild(Vec::new());
        zone.step();
        zone.silent.extend([1, TARGET, BYSTANDER]);
        for _ in 0..8 {
            zone.step();
        }
        zone.hold(true);
        let read = |zone: &mut Zone| {
            let (sent, decisions, ..) = zone.decided(vec![zone.handoff(7)]);
            let survey = zone.survey();
            let status = survey.status();
            let holds = (status.holds.operator, status.holds.zone_host);
            (sent, decisions, gate_pair(&survey), holds)
        };
        let held = |reason: Reason, holds: (bool, bool)| {
            let refused = vec![Decision::Refused(reason)];
            (0, refused, Some((State::Held, Some(reason))), holds)
        };
        let both = held(Reason::OperatorHold, (true, true));
        assert_eq!(read(&mut zone), both, "both holds");
        let left = match operator_first {
            true => {
                zone.hold(false);
                held(Reason::Hosts, (false, true))
            }
            false => {
                zone.silent.clear();
                zone.step();
                held(Reason::OperatorHold, (true, false))
            }
        };
        assert_eq!(read(&mut zone), left, "operator first: {operator_first}");
        zone.hold(false);
        zone.silent.clear();
        let admits = |zone: &mut Zone| {
            let (_, decisions, ..) = zone.decided(vec![zone.handoff(7)]);
            matches!(decisions[..], [Decision::Admitted(_)])
        };
        let admitted = (0..6).any(|_| admits(&mut zone));
        assert!(admitted, "operator first: {operator_first}");
    }
}

/// The copies sent, the gate's state and its reason on each of the eight ticks after the first `held` ticks behind
/// an admitted handoff whose every delivery returns `Unknown`, with a 10 s tick, a 20 s resend interval and a
/// progress bound of 60 s. A failed instance listing holds the gate on each of the first `held` ticks, and
/// `delayed` asserts that each of them reads that hold with no copy sent.
fn delayed(held: usize) -> Vec<(usize, State, Option<Reason>)> {
    let mut zone = admitted_under_a_short_bound();
    zone.fixture.world.deliveries.extend([Delivery::Unknown; 8]);
    let mut ticks = Vec::new();
    for tick in 0..held + 8 {
        zone.fixture.world.faults.instances = tick < held;
        zone.step();
        let outcome = zone.fixture.zone.deployed().unwrap();
        ticks.push((zone.requests().len(), outcome.state, outcome.reason));
    }
    assert_eq!(zone.unreleased(), 1, "the action keeps its slot");
    let hold = (0, State::Held, Some(Reason::ControlPlane));
    assert_eq!(ticks[..held], vec![hold; held], "{held} held ticks");
    ticks.split_off(held)
}

/// The progress bound of an action counts from the first view that passes its copy. A bound that counts from the
/// admission halts each of these handoffs `ProgressUnverified` under its hold, 70 s behind the admission, with no
/// copy sent.
#[test]
fn a_first_copy_a_hold_delays_starts_the_progress_bound_of_its_action() {
    let halt = Some(Reason::ProgressUnverified);
    for held in [0, 3, 20] {
        assert_eq!(
            delayed(held),
            [
                (1, State::Verifying, None),
                (1, State::Verifying, None),
                (2, State::Verifying, None),
                (2, State::Verifying, None),
                (3, State::Verifying, None),
                (3, State::Verifying, None),
                (4, State::Verifying, None),
                (4, State::Halted, halt),
            ],
            "a hold of {held} ticks: the first copy leaves on the tick behind the hold, a copy follows each 20 s, \
             and the gate halts on the first tick more than 60 s behind the first copy"
        );
    }
}

fn canary_admitted_under_a_short_bound() -> (Zone, ExitOperation) {
    let mut zone = Zone::new();
    for number in 1..=zone.fixture.hosts {
        zone.fixture.digests.insert(number, OLD);
    }
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(1, 1, 10 * S, 60 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let opened = (zone.fixture.zone).open_served(&gate, bounds, deadline(), 100);
    assert_eq!(opened, Ok(()));
    zone.rebuild(Vec::new());
    zone.step();
    let started = zone.decided(vec![zone.start()]);
    let admitting = (0, vec![Decision::Accepted], State::Admitting, None);
    assert_eq!(started, admitting);
    let admitted = zone.fixture.zone.deployed().unwrap().admitted.clone();
    assert_eq!(admitted.len(), 1);
    let canary = admitted[0];
    assert_eq!((canary.host, zone.unreleased()), (host(OWNER), 1));
    (zone, canary.id)
}

fn delivery_verdicts(zone: &mut Zone) -> Vec<Result<(), Reason>> {
    zone.publish();
    let survey = zone.survey();
    let [every, _] = (zone.fixture.zone.gate_answers(&survey, zone.now_us)).unwrap();
    every.1
}

#[test]
fn a_canary_whose_first_copy_its_host_s_health_withholds_past_the_progress_bound_goes_on_behind_one_resume()
 {
    let (mut zone, id) = canary_admitted_under_a_short_bound();
    let unhealthy = crate::failover::report::Health::Unhealthy;
    zone.fixture.health.insert(OWNER, unhealthy);
    let withheld = (0, vec![], State::Verifying);
    for tick in 1..=7 {
        let (sent, decisions, state, _) = zone.decided(Vec::new());
        assert_eq!((sent, decisions, state), withheld, "{tick}0 s unsent");
        if tick == 1 {
            let refused = vec![Err(Reason::HostUnhealthy)];
            assert_eq!(delivery_verdicts(&mut zone), refused);
        }
    }
    assert_eq!(zone.unreleased(), 1);
    let halt = Some(Reason::ProgressUnverified);
    let halted = |decisions: Vec<Decision>| (0, decisions, State::Halted, halt);
    assert_eq!(zone.decided(Vec::new()), halted(vec![]), "80 s unsent");
    zone.fixture.health.remove(&OWNER);
    assert_eq!(zone.decided(Vec::new()), halted(vec![]), "healthy");
    let resumed = zone.decided(vec![resumption()]);
    let sent = (1, vec![Decision::Accepted], State::Verifying, None);
    assert_eq!(resumed, sent, "a resume alone");
    let request = zone.requests()[0];
    let delivered = (request.kind, request.operation, request.owner);
    assert_eq!(delivered, (Kind::Restart, id, host(OWNER)));
    let behind = zone.decided(Vec::new());
    assert_eq!(behind, (1, vec![], State::Verifying, None), "the next tick");
    zone.restart_owner();
    for _ in 0..3 {
        zone.step();
    }
    assert_eq!((zone.unreleased(), zone.requests().len()), (0, 1));
    assert_ne!(zone.fixture.zone.deployed().unwrap().state, State::Halted);
}

fn way_back(zone: &Zone) -> Command {
    let mut command = rollback_of(zone.owner_color());
    if let Command::Rollback { release, .. } = &mut command {
        release.formats.push((NEW, FormatSet::current()));
    }
    command
}

#[test]
fn a_rollback_under_a_hold_first_read_behind_an_admission_installs_and_that_restart_never_leaves() {
    let (mut zone, id) = canary_admitted_under_a_short_bound();
    zone.hold(true);
    let held = |decisions| (0, decisions, State::Held, Some(Reason::OperatorHold));
    for _ in 0..12 {
        assert_eq!(zone.decided(Vec::new()), held(vec![]));
    }
    assert_eq!(zone.unreleased(), 1);
    let back = zone.decided(vec![way_back(&zone)]);
    assert_eq!(back, held(vec![Decision::Accepted]));
    assert_eq!(zone.unreleased(), 0);
    assert_eq!(zone.decided(Vec::new()), held(vec![]));
    zone.hold(false);
    let admitting = (0, vec![], State::Admitting, None);
    assert_eq!(zone.decided(Vec::new()), admitting);
    assert_eq!(
        zone.decided(Vec::new()),
        (1, vec![], State::Verifying, None)
    );
    let request = zone.requests()[0];
    assert_eq!((request.kind, request.owner), (Kind::Restart, host(OWNER)));
    assert_ne!(request.operation, id);
}

#[test]
fn a_rollback_under_a_hold_set_behind_a_copy_waits_for_the_restart_s_evidence() {
    for answer in [Delivery::Delivered, Delivery::Unknown] {
        let (mut zone, id) = canary_admitted_under_a_short_bound();
        zone.fixture.world.deliveries.extend([answer]);
        let sent = (1, vec![], State::Verifying, None);
        assert_eq!(zone.decided(Vec::new()), sent, "{answer:?}");
        assert_eq!(zone.requests()[0].operation, id);
        zone.hold(true);
        let held = |decision| (1, vec![decision], State::Held, Some(Reason::OperatorHold));
        for _ in 0..3 {
            let back = zone.decided(vec![way_back(&zone)]);
            assert_eq!(back, held(Decision::Refused(Reason::Busy)), "{answer:?}");
            assert_eq!(zone.unreleased(), 1, "{answer:?}");
        }
        zone.restart_owner();
        zone.step();
        zone.step();
        assert_eq!(zone.unreleased(), 0, "{answer:?}");
        let back = zone.decided(vec![way_back(&zone)]);
        assert_eq!(back, held(Decision::Accepted), "{answer:?}");
    }
}

#[test]
fn a_rollback_on_the_tick_a_restart_s_first_copy_would_leave_ends_it_ahead_of_the_send() {
    let (mut zone, id) = canary_admitted_under_a_short_bound();
    let back = zone.decided(vec![way_back(&zone)]);
    let admitting = (0, vec![Decision::Accepted], State::Admitting, None);
    assert_eq!(back, admitting);
    for _ in 0..6 {
        zone.step();
    }
    let sent = zone.requests();
    assert!(!sent.is_empty());
    assert!(sent.iter().all(|request| request.operation != id));
}

#[test]
fn a_canary_whose_first_copy_its_host_s_health_withholds_seals_verifying_with_no_reason_up_to_the_halt()
 {
    let (mut zone, _) = canary_admitted_under_a_short_bound();
    let unhealthy = crate::failover::report::Health::Unhealthy;
    zone.fixture.health.insert(OWNER, unhealthy);
    let mut read = Vec::new();
    for tick in 1..=9 {
        let part = zone.sealed();
        let mut writer = crate::failover::report::status::tests::writer();
        let sealed = writer.seal(core::slice::from_ref(&part), 1_750_000_000_000_000, 0);
        assert!(sealed.is_ok(), "{tick}0 s: {:?}", sealed.err());
        assert_eq!(zone.requests().len(), 0, "{tick}0 s");
        read.push((part.gate_state, part.gate_reason));
    }
    let halted = (Some(State::Halted), Some(Reason::ProgressUnverified));
    let at = read.iter().position(|pair| *pair == halted);
    let at = at.expect("the gate halts at the progress bound");
    assert!(at >= 6, "{read:?}");
    // The part of a tick is the status ahead of its actuation, so the first reads the admission.
    assert_eq!(read[0], (Some(State::Admitting), None));
    let verifying = (Some(State::Verifying), None);
    assert!(
        read[1..at].iter().all(|pair| *pair == verifying),
        "{read:?}"
    );
    assert!(read[at..].iter().all(|pair| *pair == halted), "{read:?}");
}

#[test]
fn a_resume_under_an_operator_s_hold_longer_than_the_progress_bound_halts_nothing_and_the_copy_leaves_behind_it()
 {
    let (mut zone, id) = canary_admitted_under_a_short_bound();
    let unhealthy = crate::failover::report::Health::Unhealthy;
    zone.fixture.health.insert(OWNER, unhealthy);
    let mut halted = false;
    for _ in 1..=9 {
        halted = zone.decided(Vec::new()).2 == State::Halted;
        if halted {
            break;
        }
    }
    assert!(halted, "the gate halts at the progress bound");
    zone.fixture.health.remove(&OWNER);
    zone.hold(true);
    let (sent, decisions, state, _) = zone.decided(vec![resumption()]);
    assert_eq!((sent, decisions), (0, vec![Decision::Accepted]));
    assert_ne!(state, State::Halted, "the resume's tick");
    // The bound of the fixture is 60 s: ten ticks under the hold pass it.
    for tick in 1..=10 {
        let (sent, _, state, reason) = zone.decided(Vec::new());
        let held = (0, State::Held, Some(Reason::OperatorHold));
        assert_eq!((sent, state, reason), held, "{tick}0 s under the hold");
    }
    zone.hold(false);
    let mut left = None;
    for tick in 1..=3 {
        let (sent, _, state, reason) = zone.decided(Vec::new());
        assert_ne!(
            state,
            State::Halted,
            "{tick}0 s behind the hold: {reason:?}"
        );
        if sent == 1 {
            left = Some(tick);
            break;
        }
    }
    assert!(left.is_some(), "the copy leaves behind the hold");
    let request = zone.requests()[0];
    let delivered = (request.kind, request.operation, request.owner);
    assert_eq!(delivered, (Kind::Restart, id, host(OWNER)));
}

#[test]
fn a_first_copy_withheld_for_a_volume_of_a_shard_the_directory_omits_names_no_reason_beside_verifying()
 {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    assert_eq!((zone.unreleased(), zone.requests().len()), (1, 0));
    let record = zone.record();
    let (generation, attempts) = (record.generation.get(), record.attempts);
    zone.bystander = Some(entry(volume(2).as_str(), 2, generation, attempts));
    zone.fixture.world.volume(volume(2), in_use());
    for number in [BYSTANDER, OWNER] {
        zone.fixture.world.attach(volume(2), instance(number));
    }
    let unnamed = (0, vec![], State::Verifying, None);
    for _ in 0..3 {
        assert_eq!(zone.decided(Vec::new()), unnamed);
    }
    let refused = vec![Err(Reason::Inventory)];
    assert_eq!(delivery_verdicts(&mut zone), refused);
}

#[test]
fn a_resume_gives_a_restart_whose_copy_left_no_new_progress_bound() {
    let (mut zone, id) = canary_admitted_under_a_short_bound();
    for tick in 1..=7 {
        let (sent, _, state, reason) = zone.decided(Vec::new());
        assert!(sent >= 1, "{tick}0 s");
        assert_eq!((state, reason), (State::Verifying, None), "{tick}0 s");
    }
    let sent = zone.requests().len();
    let copies = zone.requests();
    assert!(copies.iter().all(|request| request.operation == id));
    let halt = Some(Reason::ProgressUnverified);
    let halted = |decisions: Vec<Decision>| (sent, decisions, State::Halted, halt);
    assert_eq!(zone.decided(Vec::new()), halted(vec![]), "80 s unverified");
    let resumed = zone.decided(vec![resumption()]);
    assert_eq!(resumed, halted(vec![Decision::Accepted]), "a resume alone");
    assert_eq!(zone.unreleased(), 1);
}

/// A zone of four hosts and two shards, each with a named standby, whose open deploy phase holds an unreleased
/// restart of shard 2 under a started wave, and whose shard 1 then reads its active volume in `error`.
fn lost_under_a_wave() -> Actuated {
    let mut cell = Actuated::new(4, 2);
    for number in 1..=4 {
        cell.fixture.digests.insert(number, OLD);
    }
    for _ in 0..80 {
        if cell.designated() {
            break;
        }
        turn_over(&mut cell, None);
    }
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(2, 2, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let opened = cell.zone.open_served(&gate, bounds, deadline(), 100);
    assert_eq!(opened, Ok(()));
    assert_eq!(
        cell.zone
            .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us),
        Some(Ok(()))
    );
    for _ in 0..3 {
        turn_over(&mut cell, None);
    }
    let owner = cell.shard(2).owner;
    let color = (cell.fixture.directory().hosts().iter())
        .find(|entry| entry.host == owner)
        .unwrap()
        .placement
        .color;
    cell.zone.phased(start_of(color)).unwrap();
    turn_over(&mut cell, None);
    let started = cell.zone.deployed().unwrap();
    assert_eq!(started.decisions, [Decision::Accepted]);
    let admitted: Vec<u32> = (started.admitted.iter())
        .map(|action| action.shard.0.get())
        .collect();
    assert_eq!(admitted, [2], "{started:?}");
    cell.fixture.world.volume(volume(1), error());
    cell
}

/// A zone of four hosts and two shards, each with a named standby, whose open deploy phase holds an unreleased
/// transfer of shard 1 with its request sent, and whose shard 1 then reads its active volume in `error`.
fn lost_under_a_transfer() -> Actuated {
    let mut cell = Actuated::new(4, 2);
    for _ in 0..80 {
        if cell.designated() {
            break;
        }
        turn_over(&mut cell, None);
    }
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(2, 2, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let opened = cell.zone.open_served(&gate, bounds, deadline(), 100);
    assert_eq!(opened, Ok(()));
    assert_eq!(
        cell.zone
            .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us),
        Some(Ok(()))
    );
    for _ in 0..3 {
        turn_over(&mut cell, None);
    }
    cell.zone.command(handoff_of(&cell, 1)).unwrap();
    turn_over(&mut cell, None);
    let admitted = cell.zone.deployed().unwrap().clone();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    turn_over(&mut cell, None);
    assert_eq!(cell.fixture.world.requests.len(), 1);
    cell.fixture.world.volume(volume(1), error());
    cell
}

/// What one tick of [`lost_under_a_wave`]'s loop read and did for shard 1.
struct HoldTick {
    /// The survey's state and blocker of shard 1.
    row: (ShardState, Option<Blocker>),
    /// Whether the survey's records of shard 1 meet `plan::hold_due`.
    due: bool,
    /// Whether shard 1's stored receipt reads held after the tick's actuation; `None` with no receipt.
    held: Option<bool>,
    /// The gate's state and reason from the tick's deploy phase.
    gate: (State, Option<Reason>),
}

/// One tick of [`lost_under_a_wave`]'s loop. With `retiring`, shard 1's owner entry holds a flip request.
fn hold_tick(cell: &mut Actuated, retiring: bool) -> HoldTick {
    hold_tick_as(cell, |owned| {
        owned.flip = retiring && owned.shard.get() == 1
    })
}

/// One tick of [`lost_under_a_wave`]'s loop over the reports of [`surveyed_as`] under `edit`.
fn hold_tick_as(cell: &mut Actuated, edit: impl Fn(&mut VolumeEntry)) -> HoldTick {
    let survey = surveyed_as(cell, edit);
    cell.actuate(&survey);
    cell.enroll_listed();
    cell.now_us += 10 * S;
    let row = &survey.status().shards[0];
    assert_eq!(row.shard.get(), 1);
    let records = survey.observation().zone.as_ref().unwrap().shards[0]
        .records
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    let outcome = cell.zone.deployed().unwrap();
    HoldTick {
        row: (row.state, row.blocker),
        due: crate::failover::zone_loop::plan::hold_due(records, false),
        held: receipt(cell, 1).map(|receipt| receipt.held),
        gate: (outcome.state, outcome.reason),
    }
}

/// The loop latches a replacing shard's correlated hold in the actuation, after the survey read the shard
/// `Replacing` with no blocker, and the deploy phase of that tick reads the same survey. The gate halts
/// `ReplacementHeld` on that tick, as it does on the tick a loss with no receipt reads held, so the phase admits
/// and delivers nothing beside the hold it just wrote. A replacing shard whose hold is not due halts nothing.
#[test]
fn the_gate_halts_on_the_tick_that_latches_a_replacing_shard_s_correlated_hold() {
    use crate::failover::loss::Phase;
    let replacing = (ShardState::Replacing { phase: Phase::Open }, None);
    let mut cell = lost_under_a_wave();
    let mut isolated = hold_tick(&mut cell, false);
    for _ in 0..20 {
        assert_ne!(isolated.gate.0, State::Halted, "an isolated loss");
        if isolated.held.is_some() {
            break;
        }
        isolated = hold_tick(&mut cell, false);
    }
    assert_eq!(
        (isolated.row, isolated.due, isolated.held),
        (replacing, false, Some(false)),
        "the isolated loss starts an open, unheld receipt"
    );
    cell.fixture.world.volume(volume(2), warning());
    let latched = hold_tick(&mut cell, false);
    assert_eq!(
        (latched.row, latched.due, latched.held),
        (replacing, true, Some(true)),
        "the survey reads the shard replacing and the actuation latches its hold"
    );
    assert_eq!(
        latched.gate,
        (State::Halted, Some(Reason::ReplacementHeld)),
        "the deploy phase of the tick that latched the hold"
    );
}

#[test]
fn the_gate_halts_on_the_tick_that_latches_a_hold_due_on_kept_loss_evidence_alone() {
    use super::world::Event;
    let mut cell = lost_under_a_wave();
    let owner = cell.shard(1).owner;
    let sent = |cell: &Actuated| {
        let events = cell.fixture.world.events();
        let of = |event: &Event| matches!(event, Event::Detach(at, _) if *at == volume(1));
        events.iter().any(of)
    };
    for _ in 0..80 {
        if sent(&cell) {
            break;
        }
        assert_ne!(hold_tick(&mut cell, false).gate.0, State::Halted);
    }
    assert!(sent(&cell), "the loss fence detaches {owner:?}");
    cell.fixture.world.volume(volume(1), in_use());
    let kept = hold_tick(&mut cell, false);
    assert_eq!((kept.due, kept.held), (false, Some(false)));
    assert_ne!(kept.gate.0, State::Halted, "{:?}", kept.gate);
    cell.fixture.world.volume(volume(2), warning());
    let latched = hold_tick(&mut cell, false);
    assert_eq!(
        (latched.due, latched.held),
        (false, Some(true)),
        "the survey reads no loss and the kept evidence makes the hold due"
    );
    assert_eq!(
        latched.gate,
        (State::Halted, Some(Reason::ReplacementHeld)),
        "the deploy phase of the tick that latched the hold"
    );
}

/// A retirement request reads ahead of the loss, so the loop latches no hold for a shard whose owner raised one
/// while its lost volume stands beside another impaired volume. The gate's view carries the survey's blocker for
/// it and the gate reads no held replacement.
#[test]
fn a_due_hold_on_a_shard_that_requests_retirement_latches_nothing_and_halts_no_gate() {
    let requested = (
        ShardState::RetirementRequested,
        Some(Blocker::RetirementRequested),
    );
    let mut cell = lost_under_a_wave();
    cell.fixture.world.volume(volume(2), warning());
    let mut due = 0;
    for _ in 0..6 {
        let tick = hold_tick(&mut cell, true);
        assert_eq!((tick.row, tick.held), (requested, None));
        assert_ne!(tick.gate.0, State::Halted, "{:?}", tick.gate);
        due += usize::from(tick.due);
    }
    assert!(due > 0, "no survey read the correlated loss as a due hold");
}

/// The survey's state and blocker of one shard.
type Row = (ShardState, Option<Blocker>);

/// Shard 1 of [`shared_candidate`] while host 1, its named standby and its one candidate, is terminated and its
/// loss unconfirmed.
const STANDBY_UNKNOWN: Row = (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed));

/// Shard 1 of [`shared_candidate`] once host 1 reads lost: the shard needs a standby and no host can take it.
const UNPLACED: Row = (ShardState::NoCandidate, Some(Blocker::Placement));

/// What one tick of [`transfer_under`]'s loop read for shard 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OwnerTick {
    row: Row,
    /// HELD-RESTART-MATCH of the survey's records of shard 1.
    held: bool,
    /// The gate's state and reason from the tick's deploy phase.
    gate: (State, Option<Reason>),
}

/// One tick of `cell`'s loop over the reports of [`surveyed_as`], in which shard 1's owner reports `owner` in
/// place of its serving entry when one is given.
fn owner_tick(cell: &mut Actuated, owner: Option<VolumeEntry>) -> OwnerTick {
    let survey = owner_survey(cell, owner);
    owner_acted(cell, &survey)
}

fn owner_survey(cell: &mut Actuated, owner: Option<VolumeEntry>) -> Survey {
    surveyed_as(cell, |owned| {
        if let Some(entry) = owner.filter(|_| owned.shard.get() == 1) {
            *owned = entry;
        }
    })
}

fn owner_acted(cell: &mut Actuated, survey: &Survey) -> OwnerTick {
    cell.actuate(survey);
    cell.enroll_listed();
    cell.now_us += 10 * S;
    let row = &survey.status().shards[0];
    assert_eq!(row.shard.get(), 1);
    let view = survey.observation().zone.as_ref().unwrap();
    let records = crate::failover::zone_loop::actuate::records(view, row.shard).unwrap();
    let outcome = cell.zone.deployed().unwrap();
    OwnerTick {
        row: (row.state, row.blocker),
        held: records.held,
        gate: (outcome.state, outcome.reason),
    }
}

/// The zone of [`shared_candidate`] with the transfer of shard 1 from host 2 to host 1 admitted and its request
/// sent, host 1 then terminated, and the loop ticked with every owner serving until the survey reads shard 1 as
/// `label`: the loop, and each of those ticks.
fn transfer_under(label: Row) -> (Actuated, Vec<OwnerTick>) {
    let mut cell = transfer_sent(1);
    cell.lose(1);
    let ticks = served_until(&mut cell, label);
    (cell, ticks)
}

fn transfer_sent(number: u32) -> Actuated {
    let mut cell = shared_candidate();
    send_transfer(&mut cell, number);
    cell
}

fn send_transfer(cell: &mut Actuated, number: u32) {
    let sent = cell.fixture.world.requests.len();
    let record = cell.shard(number);
    let id = [6 + u8::try_from(number).unwrap(); 16];
    let command = Command::Handoff {
        id: ExitOperation::new(id).unwrap(),
        shard: record.shard,
        generation: record.generation,
        attempts: record.attempts,
    };
    cell.zone.phased(command).unwrap();
    turn_over(cell, None);
    let admitted = cell.zone.deployed().unwrap().clone();
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{admitted:?}"
    );
    turn_over(cell, None);
    let copies = cell.fixture.world.requests.len() - sent;
    assert!((1..=2).contains(&copies), "{copies} copies");
}

/// Ticks `cell`'s loop with every owner serving until the survey reads shard 1 as `label`: each of those ticks.
fn served_until(cell: &mut Actuated, label: Row) -> Vec<OwnerTick> {
    let mut ticks = Vec::new();
    for _ in 0..12 {
        ticks.push(owner_tick(cell, None));
        if ticks.last().unwrap().row == label {
            return ticks;
        }
    }
    panic!("shard 1 never read {label:?}: {ticks:?}");
}

/// The zone of [`shared_candidate`] with a wave started for host 2's color and the restart of shard 1 admitted,
/// sent and verified on the basic evidence of host 2's next tenure. The record names no checkpoint of that tenure,
/// so the restart stays short of full evidence and the gate watches it with no action unreleased. Host 1 is then
/// terminated, and the loop ticked with every owner serving until the survey reads shard 1 as `label`: the loop,
/// and each of those ticks.
fn restart_under(label: Row) -> (Actuated, Vec<OwnerTick>) {
    let mut cell = shared_candidate();
    for number in 1..=6 {
        cell.fixture.digests.insert(number, OLD);
    }
    turn_over(&mut cell, None);
    cell.zone.phased(start_of(Color(0))).unwrap();
    turn_over(&mut cell, None);
    let started = cell.zone.deployed().unwrap().clone();
    assert_eq!(started.decisions, [Decision::Accepted]);
    let admitted: Vec<u32> = (started.admitted.iter())
        .map(|action| action.shard.0.get())
        .collect();
    assert_eq!(admitted, [1], "{started:?}");
    turn_over(&mut cell, None);
    restart_in_place(&mut cell, 1);
    for _ in 0..3 {
        turn_over(&mut cell, None);
    }
    let waiting = cell.zone.deployed().unwrap();
    assert_eq!(
        (unreleased_of(&cell), waiting.state, waiting.reason),
        (0, State::Verifying, Some(Reason::Canary)),
        "shard 2 waits for the full evidence of shard 1's restart"
    );
    cell.lose(1);
    let ticks = served_until(&mut cell, label);
    (cell, ticks)
}

fn unreleased_of(cell: &Actuated) -> usize {
    let deploy = cell.zone.deploy.as_ref().unwrap();
    deploy.gate().unreleased().count()
}

/// A held restart of a watched transfer's outgoing owner halts the gate under a label the survey ranks ahead of
/// `RestartHeld`. The gate grades a transfer by its target's report, so the survey's reading of the owner's held
/// entry is the one the gate has. With the transfer's target terminated the survey reads shard 1 `StandbyUnknown`
/// and then, once the target reads lost, `NoCandidate` under `Placement`. Under each label the survey still reads
/// the HELD-RESTART-MATCH of the owner's report, and the deploy phase of that tick halts `RestartRefused` with
/// the transfer unreleased.
#[test]
fn a_held_restart_of_a_watched_transfer_s_owner_halts_the_gate_under_a_label_the_survey_ranks_first()
 {
    let labels = [STANDBY_UNKNOWN, UNPLACED];
    let read = labels.map(|label| {
        let (mut cell, _) = transfer_under(label);
        let held = super::held::held(&cell.shard(1));
        let tick = owner_tick(&mut cell, Some(held));
        (tick, unreleased_of(&cell))
    });
    let halted = labels.map(|row| {
        let gate = (State::Halted, Some(Reason::RestartRefused));
        let held = true;
        (OwnerTick { row, held, gate }, 1)
    });
    assert_eq!(
        read, halted,
        "the survey reads the held restart under each label, and the gate halts on it"
    );
}

/// Control of the labels alone: under `StandbyUnknown` and under `NoCandidate` with `Placement` a watched transfer
/// whose outgoing owner serves halts nothing. Every tick from the target's termination to one past the label reads
/// no held restart and leaves the gate verifying with the transfer unreleased.
#[test]
fn a_watched_transfer_whose_owner_serves_halts_no_gate_under_a_label_the_survey_ranks_first() {
    for label in [STANDBY_UNKNOWN, UNPLACED] {
        let (mut cell, mut ticks) = transfer_under(label);
        ticks.push(owner_tick(&mut cell, None));
        assert_eq!(ticks.last().unwrap().row, label);
        for tick in &ticks {
            assert_eq!(
                (tick.held, tick.gate),
                (false, (State::Verifying, None)),
                "{label:?}: {ticks:?}"
            );
        }
        assert_eq!(unreleased_of(&cell), 1, "{label:?}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Viewed {
    row: Row,
    held: bool,
    unsent: bool,
    /// The blocker the gate's view gives shard 1.
    blocker: Option<Blocker>,
    /// `searches` counts calls to `name_owner_holds` during `gate_blockers`.
    searches: u32,
    gate: (State, Option<Reason>),
}

fn viewed_tick(cell: &mut Actuated, owner: Option<VolumeEntry>) -> Viewed {
    let survey = owner_survey(cell, owner);
    let (blockers, searches) = steps_of(|| cell.zone.gate_blockers(&survey, cell.now_us));
    let blocker = blockers.unwrap()[0].1;
    let view = survey.observation().zone.as_ref().unwrap();
    let records = crate::failover::zone_loop::actuate::records(view, record_shard()).unwrap();
    let unsent = records.unsent;
    let OwnerTick { row, held, gate } = owner_acted(cell, &survey);
    Viewed {
        row,
        held,
        unsent,
        blocker,
        searches,
        gate,
    }
}

fn unsent_hold_ticks(cell: &mut Actuated) -> [Viewed; 2] {
    let serving = viewed_tick(cell, None);
    let entry = super::held::held_unsent(&cell.shard(1));
    assert!(entry.held_unsent() && !entry.held_restart(), "{entry:?}");
    [serving, viewed_tick(cell, Some(entry))]
}

fn unsent_hold_read(row: Row, searches: u32) -> [Viewed; 2] {
    let serving = Viewed {
        row,
        held: false,
        unsent: false,
        blocker: row.1,
        searches,
        gate: (State::Verifying, None),
    };
    let held = Viewed {
        unsent: true,
        blocker: Some(Blocker::RestartHeld),
        gate: (State::Halted, Some(Reason::RestartRefused)),
        ..serving
    };
    [serving, held]
}

#[test]
fn an_unsent_hold_of_a_watched_transfer_s_owner_halts_the_gate_where_the_view_searches_for_the_hold()
 {
    let mut cell = transfer_sent(1);
    let read = unsent_hold_ticks(&mut cell);
    let wanted = unsent_hold_read((ShardState::Protected, None), 1);
    assert_eq!((read, unreleased_of(&cell)), (wanted, 1));
}

#[test]
fn an_unsent_hold_of_a_watched_transfer_s_owner_halts_the_gate_where_the_view_s_pass_reads_every_hold()
 {
    let mut cell = transfer_sent(1);
    send_transfer(&mut cell, 2);
    let read = unsent_hold_ticks(&mut cell);
    let wanted = unsent_hold_read((ShardState::Protected, None), 0);
    assert_eq!((read, unreleased_of(&cell)), (wanted, 2));
}

#[test]
fn an_unsent_hold_of_a_watched_transfer_s_owner_halts_the_gate_under_a_label_the_survey_ranks_first()
 {
    for row in [STANDBY_UNKNOWN, UNPLACED] {
        let (mut cell, _) = transfer_under(row);
        let read = unsent_hold_ticks(&mut cell);
        let wanted = unsent_hold_read(row, 1);
        assert_eq!((read, unreleased_of(&cell)), (wanted, 1), "{row:?}");
    }
}

fn unsent_rerun_behind_a_parked_bump(cell: &Actuated) -> VolumeEntry {
    use crate::storage::store::sim::Arm;
    use crate::storage::store::{Outcome, Refusal, StoreError};
    let read = cell.shard(1);
    let mut first = Client::open(cell.store().clone(), MemLog::default()).unwrap();
    let stored = first
        .read::<ShardRecord>(Key::Shard(record_shard()))
        .unwrap();
    cell.store().schedule(Arm::Hold);
    assert_eq!(first.bump(&stored).err(), Some(StoreError::Unknown));
    let mut rerun = Client::open(cell.store().clone(), MemLog::default()).unwrap();
    let stored = rerun
        .read::<ShardRecord>(Key::Shard(record_shard()))
        .unwrap();
    cell.store().schedule(Arm::Unsent);
    let unsent = StoreError::Refused(Refusal::Unsent);
    assert_eq!(rerun.bump(&stored).err(), Some(unsent));
    assert_eq!(cell.shard(1), read, "neither bump has reached the record");
    let released = cell.store().release();
    assert!(
        matches!(released[..], [Outcome::Committed(_)]),
        "{released:?}"
    );
    assert_eq!(cell.shard(1).attempts, read.attempts + 1);
    super::held::held_unsent(&read)
}

fn two_views() -> [(Actuated, u32); 2] {
    let searched = transfer_sent(1);
    let mut passed = transfer_sent(1);
    send_transfer(&mut passed, 2);
    [(searched, 1), (passed, 0)]
}

#[test]
fn an_unsent_hold_behind_a_late_commit_of_an_earlier_bump_halts_the_gate_under_both_views() {
    for (mut cell, searches) in two_views() {
        let entry = unsent_rerun_behind_a_parked_bump(&cell);
        let tick = viewed_tick(&mut cell, Some(entry));
        let read = (tick.unsent, tick.held, tick.blocker, tick.searches);
        let hold = (true, false, Some(Blocker::RestartHeld), searches);
        let halted = (State::Halted, Some(Reason::RestartRefused));
        assert_eq!((read, tick.gate), (hold, halted), "searches {searches}");
    }
}

#[test]
fn a_serving_report_at_the_tenure_of_a_late_commit_sets_no_unsent_flag_and_halts_nothing_restart_refused()
 {
    for (mut cell, searches) in two_views() {
        unsent_rerun_behind_a_parked_bump(&cell);
        let tick = viewed_tick(&mut cell, None);
        let read = (tick.unsent, tick.held, tick.blocker, tick.searches);
        assert_eq!(read, (false, false, tick.row.1, searches), "{tick:?}");
        assert_ne!(tick.gate.1, Some(Reason::RestartRefused), "{tick:?}");
    }
}

#[test]
fn a_handoff_commanded_on_the_tick_its_owner_reports_an_unsent_hold_is_refused_and_halts_no_gate() {
    for watched in [false, true] {
        let mut cell = shared_candidate();
        if watched {
            send_transfer(&mut cell, 2);
        }
        let entry = super::held::held_unsent(&cell.shard(1));
        cell.zone.command(handoff_of(&cell, 1)).unwrap();
        let tick = viewed_tick(&mut cell, Some(entry));
        let decided = cell.zone.deployed().unwrap().clone();
        assert_eq!(
            decided.decisions,
            [Decision::Refused(Reason::OwnerNotServing)],
            "watched {watched}"
        );
        let gate = match watched {
            true => (State::Verifying, None),
            false => (State::Idle, Some(Reason::NoWave)),
        };
        let read = Viewed {
            row: (ShardState::Protected, None),
            held: false,
            unsent: true,
            blocker: None,
            searches: u32::from(watched),
            gate,
        };
        assert_eq!(
            (tick, unreleased_of(&cell)),
            (read, usize::from(watched)),
            "watched {watched}"
        );
    }
}

/// Shard 1's owner entry at its record's tenure in phase `Held` with `recovery` as its last recovery: a device hold,
/// or, with a restart refused `recorded-holder`, a recorded-holder hold.
fn held_owner_entry(cell: &Actuated, recovery: Recovery) -> VolumeEntry {
    let record = cell.shard(1);
    let (generation, attempts) = (record.generation.get(), record.attempts);
    VolumeEntry {
        phase: Some(crate::failover::report::Phase::Held),
        recovery,
        ..entry(record.active.as_str(), 1, generation, attempts)
    }
}

/// A restart refused `recorded-holder`.
fn recorded_holder_refusal() -> Recovery {
    use crate::failover::report::{RecoveryCheck, RecoveryKind};
    Recovery {
        kind: Some(RecoveryKind::Restart),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::RecordedHolder),
        ..Recovery::UNAVAILABLE
    }
}

/// OWNER-HOLD for the two holds of the owner's entry: under `StandbyUnknown` and under `NoCandidate` with
/// `Placement`, a recorded-holder hold and a device hold of a watched transfer's outgoing owner each halt the gate
/// `RestartRefused` on the tick the owner reports it, with the transfer unreleased. The survey names the shard by
/// the other label in every case and reads no held restart.
#[test]
fn a_recorded_holder_or_device_hold_of_a_watched_transfer_s_owner_halts_the_gate_under_a_label_the_survey_ranks_first()
 {
    let holds = [
        ("a recorded-holder hold", recorded_holder_refusal()),
        ("a device hold", Recovery::UNAVAILABLE),
    ];
    let (mut read, mut halted) = (Vec::new(), Vec::new());
    for (hold, recovery) in holds {
        for row in [STANDBY_UNKNOWN, UNPLACED] {
            let (mut cell, _) = transfer_under(row);
            let entry = held_owner_entry(&cell, recovery);
            let tick = owner_tick(&mut cell, Some(entry));
            read.push((hold, tick, unreleased_of(&cell)));
            let gate = (State::Halted, Some(Reason::RestartRefused));
            let held = false;
            halted.push((hold, OwnerTick { row, held, gate }, 1));
        }
    }
    assert_eq!(read, halted);
}

/// OWNER-HOLD for a watched action that is no longer unreleased: a restart that holds basic evidence without full
/// evidence. Under `StandbyUnknown` and under `NoCandidate` with `Placement` no tick halts the gate while the
/// restart's owner serves, and the gate halts `RestartRefused` on the tick the owner's entry reads a device hold.
/// The restart's grade reads no refusal from that entry, so the view's blocker is the gate's one reading of the
/// hold.
#[test]
fn a_device_hold_of_a_restart_s_owner_short_of_full_evidence_halts_the_gate_under_a_label_the_survey_ranks_first()
 {
    for row in [STANDBY_UNKNOWN, UNPLACED] {
        let (mut cell, ticks) = restart_under(row);
        for tick in &ticks {
            assert_eq!(
                (tick.held, tick.gate.0 == State::Halted),
                (false, false),
                "{row:?}: {ticks:?}"
            );
        }
        let entry = held_owner_entry(&cell, Recovery::UNAVAILABLE);
        let tick = owner_tick(&mut cell, Some(entry));
        let gate = (State::Halted, Some(Reason::RestartRefused));
        let held = false;
        assert_eq!(tick, OwnerTick { row, held, gate }, "{row:?}");
        assert_eq!(unreleased_of(&cell), 0, "{row:?}");
    }
}

#[test]
fn a_remembered_first_format_hold_of_a_watched_restart_s_owner_halts_the_gate_under_a_census_full_row()
 {
    use crate::failover::records::EventKind;
    use crate::failover::report::{Ended, Metadata};
    let row = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    let tick = |remembered: bool| {
        let (mut cell, _) = restart_under(UNPLACED);
        let owner = cell.shard(1).owner;
        cell.fixture.owners_serve = false;
        if remembered {
            surveyed_keeping(&mut cell, |owned| {
                if owned.shard.get() == 1 {
                    owned.metadata = Some(Metadata::Unformatted);
                    owned.ended = Some(Ended::Held);
                }
                true
            });
        }
        super::actuate::plant_volume(&cell, 1, |volume| {
            let seq = volume.live(owner).expect("the owner's live attach");
            let ended = volume.events.iter_mut().find(|e| e.seq == seq);
            ended.expect("the owner's entry").kind = EventKind::Ended;
        });
        let mut survey = surveyed_keeping(&mut cell, |owned| owned.shard.get() != 1);
        let edit = survey.edit();
        let view = edit.observation.zone.as_mut().unwrap();
        let live = crate::failover::zone_loop::evidence::HostEvidence::Live;
        let seen = view.hosts.iter().find(|seen| seen.entry.host == owner);
        assert_eq!(
            seen.map(|seen| seen.verdict),
            Some(live),
            "the owner's host"
        );
        let records = view.shards[0].records.as_mut().unwrap().as_mut().unwrap();
        assert_eq!(records.record.shard.get(), 1);
        assert!(records.entries.is_empty(), "{:?}", records.entries);
        assert!(!records.held && !records.unsent);
        assert_eq!(records.active.live(owner), None);
        assert_eq!(records.unformatted, remembered);
        let status = &mut edit.status.shards[0];
        (status.state, status.blocker) = row;
        (owner_acted(&mut cell, &survey), unreleased_of(&cell))
    };
    let (control, unreleased) = tick(false);
    assert_eq!((control.row, control.held, unreleased), (row, false, 0));
    assert_ne!(control.gate.0, State::Halted, "control: {control:?}");
    let gate = (State::Halted, Some(Reason::RestartRefused));
    let held = false;
    assert_eq!(tick(true), (OwnerTick { row, held, gate }, 0));
}

/// The survey's blocker still reaches the gate where the owner's records show no hold. Host 1, the transfer's
/// target, reports a held entry of shard 1's volume and is then terminated; once it reads lost the shard needs a
/// standby. While the owner serves, the survey names the shard `NoCandidate` under `Placement` and the gate keeps
/// verifying. On the tick the owner's entry reads short of serving, DEVICE-HOLD-GUARD names the shard
/// `DeviceFailureHold` for host 1's hold: the owner's own entry holds nothing, and the gate halts on the
/// survey's label.
#[test]
fn a_device_hold_the_survey_names_for_another_attached_host_halts_a_watched_transfer() {
    for foreign in [false, true] {
        let mut cell = shared_candidate();
        cell.zone.command(handoff_of(&cell, 1)).unwrap();
        turn_over(&mut cell, None);
        turn_over(&mut cell, None);
        assert_eq!(unreleased_of(&cell), 1);
        let record = cell.shard(1);
        let held = VolumeEntry {
            shard: record.shard,
            phase: Some(crate::failover::report::Phase::Held),
            ..bare(record.active.as_str(), RecordedRole::Standby)
        };
        cell.fixture.publish(1, &[held]);
        cell.lose(1);
        let mut served = owner_tick(&mut cell, None);
        for _ in 0..12 {
            assert_eq!(
                (served.held, served.gate),
                (false, (State::Verifying, None))
            );
            if served.row == UNPLACED {
                break;
            }
            served = owner_tick(&mut cell, None);
        }
        assert_eq!(served.row, UNPLACED);
        let starting = VolumeEntry {
            serving: None,
            ..entry(
                record.active.as_str(),
                1,
                record.generation.get(),
                record.attempts,
            )
        };
        if foreign {
            super::actuate::plant_volume(&cell, 1, |held| {
                held.shard = Some(super::actuate::shard(9));
            });
        }
        let guarded = owner_tick(&mut cell, Some(starting));
        assert_eq!(
            guarded,
            OwnerTick {
                row: (ShardState::NoCandidate, Some(Blocker::DeviceFailureHold)),
                held: false,
                gate: (State::Halted, Some(Reason::RestartRefused)),
            }
        );
        assert_eq!(unreleased_of(&cell), 1);
    }
}

/// HOLD-DUE on a shard with no watched action: a replacing shard whose correlated hold comes due halts the gate
/// `ReplacementHeld` also while its owner's entry reads a device hold. The view reads no owner's hold for shard 1,
/// and a view that named that hold for every shard, ahead of the due hold, would halt nothing on the tick that
/// latches the hold.
#[test]
fn a_due_hold_on_a_shard_whose_owner_reports_a_device_hold_halts_as_a_held_replacement() {
    use crate::failover::loss::Phase;
    let replacing = (ShardState::Replacing { phase: Phase::Open }, None);
    let mut cell = lost_under_a_wave();
    for _ in 0..20 {
        if hold_tick(&mut cell, false).held.is_some() {
            break;
        }
    }
    cell.fixture.world.volume(volume(2), warning());
    let held = held_owner_entry(&cell, Recovery::UNAVAILABLE);
    let latched = hold_tick_as(&mut cell, |owned| {
        if owned.shard.get() == 1 {
            *owned = held;
        }
    });
    assert_eq!(
        (latched.row, latched.due, latched.held),
        (replacing, true, Some(true)),
        "the survey reads the shard replacing and the actuation latches its hold"
    );
    assert_eq!(latched.gate, (State::Halted, Some(Reason::ReplacementHeld)));
}

/// HOLD-DUE stands ahead of OWNER-HOLD on a shard the gate watches an action on. Shard 1 holds an unreleased
/// transfer when its volume is lost. On the tick its correlated hold comes due, with its owner's entry reading a
/// device hold, the view names the correlated hold and the gate halts `ReplacementHeld`, with the transfer still
/// unreleased. The owner's hold named in its place would halt `RestartRefused`.
#[test]
fn a_due_hold_on_a_watched_shard_whose_owner_reports_a_device_hold_halts_as_a_held_replacement() {
    use crate::failover::loss::Phase;
    let replacing = (ShardState::Replacing { phase: Phase::Open }, None);
    let mut cell = lost_under_a_transfer();
    let mut isolated = hold_tick(&mut cell, false);
    for _ in 0..20 {
        assert_ne!(isolated.gate.0, State::Halted, "an isolated loss");
        if isolated.held.is_some() {
            break;
        }
        isolated = hold_tick(&mut cell, false);
    }
    assert_eq!(
        (isolated.row, isolated.due, isolated.held),
        (replacing, false, Some(false)),
        "the isolated loss starts an open, unheld receipt"
    );
    cell.fixture.world.volume(volume(2), warning());
    let held = held_owner_entry(&cell, Recovery::UNAVAILABLE);
    let latched = hold_tick_as(&mut cell, |owned| {
        if owned.shard.get() == 1 {
            *owned = held;
        }
    });
    assert_eq!(
        (latched.row, latched.due, latched.held),
        (replacing, true, Some(true)),
        "the survey reads the shard replacing and the actuation latches its hold"
    );
    assert_eq!(latched.gate, (State::Halted, Some(Reason::ReplacementHeld)));
    assert_eq!(unreleased_of(&cell), 1);
}

/// The blocker of each shard in the gate's view of a tick, by shard number, and the runs of the step behind the
/// view's pass, for a gate that holds `rows` rows. The zone is [`Zone::new`]'s with the transfer of its shard
/// admitted and the gate rebuilt from a log of `rows` copies of that action, each under its own id, so every row
/// names shard 1. The tick's survey holds twelve shards numbered from 1, each a copy of shard 1 whose records show
/// a held restart of the owner and whose row carries `LossUnconfirmed`.
fn view_under_rows(rows: u8) -> (Vec<(u32, Option<Blocker>)>, u32) {
    view_with_a_held_row(rows, None)
}

/// [`view_under_rows`] with the survey's row of the shard `held`, where it names one, reading `ReplacementHeld`
/// under the correlated hold in place of `LossUnconfirmed`.
fn view_with_a_held_row(rows: u8, held: Option<u32>) -> (Vec<(u32, Option<Blocker>)>, u32) {
    use crate::failover::zone_loop::observe::ShardView;
    use crate::failover::zone_loop::plan::owner_hold;
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    let deploy = zone.fixture.zone.deploy.as_ref().unwrap();
    let first = *deploy.gate().unreleased().next().unwrap();
    let log = (0..rows).map(|row| crate::failover::rollout::Action {
        id: ExitOperation::new([7 + row; 16]).unwrap(),
        ..first
    });
    zone.open(200);
    zone.rebuild(log.collect());
    let mut survey = zone.survey();
    let view = survey.edit().observation.zone.as_mut().unwrap();
    let mut records = view.shards[0].records.clone().unwrap().unwrap();
    records.held = true;
    assert_eq!(owner_hold(&records), Some(Blocker::RestartHeld));
    let shard = |number| crate::net::ownership::Shard::new(number).unwrap();
    view.shards = (1..=12)
        .map(|number| ShardView {
            shard: shard(number),
            owner: Some(records.record.owner),
            records: Ok(Some(records.clone())),
        })
        .collect();
    let mut row = survey.status().shards[0];
    row.blocker = Some(Blocker::LossUnconfirmed);
    survey.edit().status.shards = (1..=12)
        .map(|number| {
            let mut row = row;
            row.shard = shard(number);
            if held == Some(number) {
                row.state = ShardState::ReplacementHeld;
                row.blocker = Some(Blocker::CorrelatedHold);
            }
            row
        })
        .collect();
    let (blockers, steps) = steps_of(|| zone.fixture.zone.gate_blockers(&survey, zone.now_us));
    let blockers = (blockers.unwrap().into_iter())
        .map(|(shard, blocker)| (shard.get(), blocker))
        .collect();
    (blockers, steps)
}

/// PASS-SHARE, below the share: in a view of twelve shards a gate that holds one row, a sixty-fourth of the view
/// rounded up, has the view's pass read no owner's hold and the step behind it run once, for the shard the gate
/// can watch an action on. Shard 1, which the row names, takes its owner's hold, and each other shard keeps the
/// survey's blocker though its records show the owner's hold.
#[test]
fn the_view_names_the_owner_s_hold_on_the_watchable_shards_alone_while_the_gate_s_rows_are_at_most_a_sixty_fourth_of_its_shards()
 {
    let (read, steps) = view_under_rows(1);
    let wanted: Vec<(u32, Option<Blocker>)> = (1..=12)
        .map(|number| match number {
            1 => (1, Some(Blocker::RestartHeld)),
            other => (other, Some(Blocker::LossUnconfirmed)),
        })
        .collect();
    assert_eq!((read, steps), (wanted, 1));
}

/// PASS-SHARE, above the share: with two rows in the gate, one more than a sixty-fourth of the same view rounded
/// up, the view's one pass reads the owner's hold of every shard, and no step runs behind it: the tick makes one
/// pass of the view.
#[test]
fn the_view_names_the_owner_s_hold_on_every_shard_in_its_one_pass_once_the_gate_s_rows_pass_a_sixty_fourth_of_its_shards()
 {
    let (read, steps) = view_under_rows(2);
    let wanted: Vec<(u32, Option<Blocker>)> = (1..=12)
        .map(|number| (number, Some(Blocker::RestartHeld)))
        .collect();
    assert_eq!((read, steps), (wanted, 0));
}

/// PASS-SHARE, the survey's correlated hold: a shard whose survey row reads `ReplacementHeld` under the
/// correlated hold and whose records show the owner's hold carries the correlated hold in the view under one row
/// of the gate and under two, on the shard the gate's rows name and on another. Below the share the step leaves
/// it in place, and above the share the view's pass does; each other shard reads as it does with no such row.
#[test]
fn a_correlated_hold_that_the_survey_names_stands_ahead_of_the_owner_s_hold_under_one_row_and_under_two()
 {
    for held in [1, 12] {
        for (rows, steps) in [(1, 1), (2, 0)] {
            let (read, stepped) = view_with_a_held_row(rows, Some(held));
            let (plain, _) = view_under_rows(rows);
            let wanted: Vec<(u32, Option<Blocker>)> = (plain.into_iter())
                .map(|(number, blocker)| match number == held {
                    true => (number, Some(Blocker::CorrelatedHold)),
                    false => (number, blocker),
                })
                .collect();
            assert_eq!(
                (read, stepped),
                (wanted, steps),
                "shard {held}, {rows} rows"
            );
        }
    }
}

/// A retained earlier artifact, the target of [`rollback_of`].
const RETAINED: [u8; 32] = [0x0C; 32];

/// A `Rollback` of release 9 toward `RETAINED` for `color`, with a format set for `OLD` and `RETAINED`.
fn rollback_of(color: Color) -> Command {
    use crate::failover::rollout::{Authorization, FormatSet, Release, Wave};
    let current = FormatSet::current();
    Command::Rollback {
        order: mint(),
        authorization: Authorization {
            wave: Wave { zone: ZONE, color },
            target: RETAINED,
            until_us: u64::MAX - 1,
        },
        release: Release {
            id: 9,
            target: RETAINED,
            configuration: [0x22; 32],
            policy: 1,
            colors: vec![color],
            formats: vec![(OLD, current), (RETAINED, current)],
        },
    }
}

pub(crate) const UNREPORTED: &str =
    "a zone host with no accepted report since the loop's start did not hold the wave rebuilding";
pub(crate) const UNREAD: &str = "a zone host with no fresh report did not hold the wave stale";
pub(crate) const REQUESTED: &str =
    "an action was admitted or a request sent while the gate held for a host it could not read";
pub(crate) const RETIRED: &str = "a host the directory retired kept the wave held";

/// Sets the schema field of a sealed report to one above the reader's, which the reader refuses at that field.
fn on_another_schema(bytes: &mut [u8]) {
    let schema = crate::failover::report::READS.1 + 1;
    bytes[4..6].copy_from_slice(&schema.to_be_bytes());
}

/// What one tick left: the deploy phase's outcome, the survey's warm-up hold, the schema refusals the loop's status
/// part has counted, and the requests the zone's hosts have been handed.
struct Ticked {
    outcome: crate::failover::rollout::TickOutcome,
    warm_up: bool,
    schema: u32,
    requests: usize,
}

impl Ticked {
    fn gate(&self) -> (State, Option<Reason>) {
        (self.outcome.state, self.outcome.reason)
    }

    /// The hosts of the actions the tick admitted.
    fn admitted(&self) -> Vec<u64> {
        (self.outcome.admitted.iter())
            .map(|action| action.host.get())
            .collect()
    }
}

impl Zone {
    /// One tick in which each host of `foreign` answers its report read with the report it sealed for the tick, its
    /// schema field then reading one above the reader's.
    fn tick_with(&mut self, foreign: &[u64]) -> Ticked {
        use crate::failover::report::status::{REFUSED, Refused};
        self.publish();
        for number in foreign {
            on_another_schema(self.fixture.world.reports.get_mut(&host(*number)).unwrap());
        }
        let directory = Ok(self.fixture.directory());
        let tick = (self.fixture.zone).tick(directory, &mut self.fixture.world, self.now_us);
        let survey = self.actuated(tick.survey);
        let schema = REFUSED.iter().position(|kind| *kind == Refused::Schema);
        Ticked {
            outcome: self.fixture.zone.deployed().unwrap().clone(),
            warm_up: survey.status().holds.warm_up,
            schema: tick.part.events.refused[schema.unwrap()],
            requests: self.fixture.world.requests.len(),
        }
    }

    fn ticks_with(&mut self, foreign: &[u64], count: usize) -> Vec<Ticked> {
        (0..count).map(|_| self.tick_with(foreign)).collect()
    }

    /// Queues a rollback of the owner's color and returns the `count` ticks from the one that decides it.
    fn rolled_back(&mut self, foreign: &[u64], count: usize) -> Vec<Ticked> {
        let command = rollback_of(self.owner_color());
        self.fixture.zone.phased(command).unwrap();
        self.ticks_with(foreign, count)
    }

    /// The hosts handed a request, in the order of the requests.
    fn targets(&self) -> Vec<u64> {
        (self.fixture.world.requests.iter())
            .map(|(to, _)| to.get())
            .collect()
    }
}

/// The failures of `ticks`, each of which must read the gate held for `reason`, in a zone that holds no request
/// and no unreleased action after them: `unheld` for a tick in another state or under another reason, and
/// [`REQUESTED`] for an admission, a request or an unreleased action.
fn hold_failures(
    zone: &Zone,
    ticks: &[Ticked],
    reason: Reason,
    unheld: &'static str,
) -> Vec<&'static str> {
    let mut failures = Vec::new();
    if ticks
        .iter()
        .any(|tick| tick.gate() != (State::Held, Some(reason)))
    {
        failures.push(unheld);
    }
    let admitted = ticks.iter().any(|tick| !tick.outcome.admitted.is_empty());
    if admitted || !zone.targets().is_empty() || zone.unreleased() != 0 {
        failures.push(REQUESTED);
    }
    failures
}

/// The gate's state and reason after each tick of a run.
type Gates = Vec<(State, Option<Reason>)>;

fn gates(ticks: &[Ticked]) -> Gates {
    ticks.iter().map(Ticked::gate).collect()
}

/// The schema refusals each tick of `ticks` added to the count `before` held.
fn refusals(before: &Ticked, ticks: &[Ticked]) -> Vec<u32> {
    let counts = std::iter::once(before).chain(ticks).map(|tick| tick.schema);
    let counts: Vec<u32> = counts.collect();
    counts.windows(2).map(|pair| pair[1] - pair[0]).collect()
}

/// Asserts the ending of a rollback among hosts that all report under the reader's schema: no schema refusal, the
/// command accepted, the owner's restart admitted on the command's tick and its one request handed to the owner.
fn assert_restarted(zone: &Zone, before: &Ticked, ticks: &[Ticked]) {
    assert!(refusals(before, ticks).iter().all(|count| *count == 0));
    assert_eq!(ticks[0].outcome.decisions, [Decision::Accepted]);
    assert_eq!(ticks[0].gate(), (State::Admitting, None));
    assert_eq!(ticks[0].admitted(), [OWNER]);
    let mut targets = zone.targets();
    targets.dedup();
    assert_eq!((targets, zone.unreleased()), (vec![OWNER], 1));
}

/// A zone whose host `BYSTANDER`, of the owner's color and owner of no shard, has answered every report read since
/// the loop's start: under another schema when `foreign`, so the loop has accepted no report of it, and under the
/// reader's schema otherwise. Its deploy phase is open and rebuilt. Returns the zone and its last tick.
fn read_since_the_start(foreign: bool) -> (Zone, Ticked) {
    let mut zone = Zone::answering(BYSTANDER, |fixture| {
        let mut bytes = fixture.sealed(BYSTANDER, &[]);
        if foreign {
            on_another_schema(&mut bytes);
        }
        bytes
    });
    zone.silent.clear();
    for number in 1..=zone.fixture.hosts {
        zone.fixture.digests.insert(number, OLD);
    }
    zone.open(100);
    zone.rebuild(Vec::new());
    let foreign: &[u64] = if foreign { &[BYSTANDER] } else { &[] };
    let before = zone.ticks_with(foreign, 3).pop().unwrap();
    (zone, before)
}

/// A zone whose four hosts report the build `OLD` under the reader's schema, with its deploy phase open and
/// rebuilt, and its last tick.
fn reporting_old() -> (Zone, Ticked) {
    let mut zone = Zone::new();
    for number in 1..=zone.fixture.hosts {
        zone.fixture.digests.insert(number, OLD);
    }
    zone.open(100);
    zone.rebuild(Vec::new());
    let before = zone.tick_with(&[]);
    (zone, before)
}

/// A rollback beside host `BYSTANDER` on another schema since the loop's start: the failures of the eight ticks
/// from the command's, which must each hold `Rebuilding` with nothing admitted or sent, and each tick's gate.
fn unaccepted_host_failures() -> (Vec<&'static str>, Gates) {
    let (mut zone, before) = read_since_the_start(true);
    let ticks = zone.rolled_back(&[BYSTANDER], 8);
    assert_eq!(refusals(&before, &ticks), [1; 8]);
    assert_eq!(ticks[0].outcome.decisions, [Decision::Accepted]);
    assert!(
        ticks.iter().all(|tick| !tick.warm_up),
        "the loop's own warm-up ended before the command"
    );
    let failures = hold_failures(&zone, &ticks, Reason::Rebuilding, UNREPORTED);
    (failures, gates(&ticks))
}

/// The loop refuses a report of another schema at its schema field, so a host that has sealed nothing else since
/// the loop's start is a host with no accepted report, and the gate's view reads the warm-up input for it after the
/// loop's own warm-up has ended. The rollback has no report of the host to compare and is accepted; each tick then
/// holds `Rebuilding` and no host is handed a request. With the same host on the reader's schema the same steps
/// admit the owner's restart and send its request.
#[test]
fn a_host_on_another_report_schema_since_the_loop_s_start_holds_an_accepted_rollback_rebuilding() {
    let (mut zone, before) = read_since_the_start(false);
    let ticks = zone.rolled_back(&[], 8);
    assert_restarted(&zone, &before, &ticks);
    let (failures, gates) = unaccepted_host_failures();
    assert_eq!(gates, [(State::Held, Some(Reason::Rebuilding)); 8]);
    assert_eq!(failures, Vec::<&str>::new());
}

#[test]
fn control_unreported_unread_fails_the_unaccepted_host_scenario() {
    let (failures, gates) = with_plant(Plant::UnreportedUnread, unaccepted_host_failures);
    assert_eq!(
        failures,
        [
            "a zone host with no accepted report since the loop's start did not hold the wave rebuilding"
        ]
    );
    assert_eq!(gates, [(State::Held, Some(Reason::Stale)); 8]);
}

/// Every host reports `OLD`; host `changed` then seals under another schema, and six ticks later, with the last
/// report the loop accepted from it past the fresh window, a rollback of its color is queued. Returns the zone, the
/// failures of the ten ticks from the command's, which must each hold `Stale` with nothing admitted or sent, and
/// each tick's gate.
fn stale_host_failures(changed: u64) -> (Zone, Vec<&'static str>, Gates) {
    let (mut zone, _) = reporting_old();
    let before = zone.ticks_with(&[changed], 6).pop().unwrap();
    let ticks = zone.rolled_back(&[changed], 10);
    assert_eq!(refusals(&before, &ticks), [1; 10]);
    assert_eq!(ticks[0].outcome.decisions, [Decision::Accepted]);
    let failures = hold_failures(&zone, &ticks, Reason::Stale, UNREAD);
    (zone, failures, gates(&ticks))
}

/// A host that moves to another schema keeps the last report the loop accepted from it, which leaves the fresh
/// window three ticks later. A rollback after that is accepted: the gate has no fresh report of the host, and the
/// build its last accepted report names is one the release lists. Each tick then holds `Stale` and no host is
/// handed a request, whether the host owns no shard or is the owner the rollback would restart. For that owner a
/// handoff of its shard is refused `Stale` as well. With every host on the reader's schema the same steps admit
/// the owner's restart and send its request, and the handoff commanded under that restart is refused `Busy`.
#[test]
fn a_host_that_moves_to_another_report_schema_holds_an_accepted_rollback_stale_and_its_shard_takes_no_handoff()
 {
    let (mut zone, _) = reporting_old();
    let before = zone.ticks_with(&[], 6).pop().unwrap();
    let ticks = zone.rolled_back(&[], 10);
    assert_restarted(&zone, &before, &ticks);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let handoff = zone.tick_with(&[]);
    assert_eq!(handoff.outcome.decisions, [Decision::Refused(Reason::Busy)]);
    let restart = Detail::Unreleased {
        host: host(OWNER),
        id: ticks[0].outcome.admitted[0].id,
    };
    assert_eq!(handoff.outcome.details, [Some(restart)]);

    let (_, failures, gates) = stale_host_failures(BYSTANDER);
    assert_eq!(gates, [(State::Held, Some(Reason::Stale)); 10]);
    assert_eq!(failures, Vec::<&str>::new());

    let (mut zone, failures, gates) = stale_host_failures(OWNER);
    assert_eq!(gates, [(State::Held, Some(Reason::Stale)); 10]);
    assert_eq!(failures, Vec::<&str>::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    let handoff = [zone.tick_with(&[OWNER])];
    assert_eq!(
        handoff[0].outcome.decisions,
        [Decision::Refused(Reason::Stale)]
    );
    assert_eq!(
        hold_failures(&zone, &handoff, Reason::Stale, UNREAD),
        Vec::<&str>::new()
    );
}

/// The planted gate admits and sends the owner's restart beside a host it holds no fresh report of. The scenario
/// reads the bystander, since the owner's own stale report refuses its restart at the admission checks too.
#[test]
fn control_build_unread_fails_the_stale_host_scenario() {
    use crate::failover::rollout::tests::{Plant, with_plant};
    let (_, failures, gates) = with_plant(Plant::BuildUnread, || stale_host_failures(BYSTANDER));
    assert_eq!(
        failures,
        [
            "a zone host with no fresh report did not hold the wave stale",
            "an action was admitted or a request sent while the gate held for a host it could not read"
        ]
    );
    assert_eq!(gates[0], (State::Admitting, None));
}

/// The stale hold of [`stale_host_failures`] for host `BYSTANDER`, then a directory version that reads the host
/// retired while it still seals under another schema: the failures of the hold, [`RETIRED`] unless the tick that
/// reads the retirement admits the owner's restart and the next hands the owner its one request, and the gate of
/// each of the three ticks from that one.
fn retirement_failures() -> (Vec<&'static str>, Gates) {
    let (mut zone, mut failures, _) = stale_host_failures(BYSTANDER);
    let listing = zone.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.hosts[BYSTANDER as usize - 1].state = DirectoryState::Retired;
    let ticks = zone.ticks_with(&[BYSTANDER], 3);
    let requests: Vec<usize> = ticks.iter().map(|tick| tick.requests).collect();
    if ticks[0].admitted() != [OWNER] || requests != [0, 1, 1] || zone.targets() != [OWNER] {
        failures.push(RETIRED);
    }
    (failures, gates(&ticks))
}

/// A retired host is outside the gate's view, so the hold a host on another schema causes ends on the tick the
/// directory reads it retired: that tick admits the owner's restart and the next sends its request, as the same
/// rollback does with every host on the reader's schema. Nothing the host seals after its retirement holds the wave.
#[test]
fn the_retirement_of_a_host_on_another_report_schema_ends_the_hold_it_caused() {
    let (failures, gates) = retirement_failures();
    let verifying = (State::Verifying, None);
    assert_eq!(gates, [(State::Admitting, None), verifying, verifying]);
    assert_eq!(failures, Vec::<&str>::new());
}

#[test]
fn control_retired_kept_fails_the_retirement_scenario() {
    let (failures, gates) = with_plant(Plant::RetiredKept, retirement_failures);
    assert_eq!(
        failures,
        ["a host the directory retired kept the wave held"]
    );
    assert_eq!(gates, [(State::Held, Some(Reason::Stale)); 3]);
}

/// A refused report changes no state of the loop, so for one fresh window after a host moves to another schema the
/// gate's view still carries the last report the loop accepted from it, and the gate compares that report's build.
/// A rollback decided on the first tick whose intake refuses the host's bytes is accepted on that report and admits
/// the owner's restart; the next tick, whose intake refuses the host's bytes again, hands the owner its request.
/// Three ticks after the command's the report leaves the fresh window and the gate holds `Stale` with the restart
/// unreleased and no second request. With every host on the reader's schema the same steps admit the same restart
/// and the gate keeps verifying it.
#[test]
fn a_rollback_inside_the_fresh_window_of_a_host_s_last_accepted_report_is_judged_on_that_report() {
    let verifying = (State::Verifying, None);
    let (mut zone, before) = reporting_old();
    let ticks = zone.rolled_back(&[], 6);
    assert_restarted(&zone, &before, &ticks);
    assert_eq!(gates(&ticks)[1..], [verifying; 5]);

    let (mut zone, before) = reporting_old();
    let ticks = zone.rolled_back(&[BYSTANDER], 6);
    assert_eq!(refusals(&before, &ticks), [1; 6]);
    assert_eq!(ticks[0].outcome.decisions, [Decision::Accepted]);
    assert_eq!(ticks[0].admitted(), [OWNER]);
    let stale = (State::Held, Some(Reason::Stale));
    assert_eq!(
        gates(&ticks),
        [
            (State::Admitting, None),
            verifying,
            verifying,
            stale,
            stale,
            stale
        ]
    );
    let requests: Vec<usize> = ticks.iter().map(|tick| tick.requests).collect();
    assert_eq!(requests, [0, 1, 1, 1, 1, 1]);
    assert_eq!((zone.targets(), zone.unreleased()), (vec![OWNER], 1));
}

impl Zone {
    fn latch(&mut self) -> (State, Option<Reason>) {
        self.fixture.zone.command(self.handoff(7)).unwrap();
        for _ in 0..70 {
            self.step();
        }
        let halted = (State::Halted, Some(Reason::ProgressUnverified));
        let outcome = self.fixture.zone.deployed().unwrap();
        assert_eq!((outcome.state, outcome.reason), halted);
        assert_eq!(self.fixture.zone.gate().unwrap().halt(), halted.1);
        halted
    }

    fn latch_and_abandon(&mut self) -> (State, Option<Reason>) {
        let halted = self.latch();
        let id = ExitOperation::new([7; 16]).unwrap();
        self.fixture.zone.command(Command::Abandon { id }).unwrap();
        self.step();
        let outcome = self.fixture.zone.deployed().unwrap();
        assert_eq!(outcome.decisions, [Decision::Accepted]);
        assert_eq!((outcome.state, outcome.reason), halted);
        assert_eq!(self.fixture.zone.gate().unwrap().halt(), halted.1);
        assert_eq!(self.unreleased(), 0);
        self.resume_in_place(cancel_identity(id));
        halted
    }

    fn resume_in_place(&mut self, operation: ExitOperation) {
        self.exit = Some(operation);
        self.exit_status = ExitStatus::Resumed(Resume::Deadline);
    }
}

fn decided_over_a_halt(
    zone: &mut Zone,
    command: Command,
    halted: (State, Option<Reason>),
) -> crate::failover::rollout::TickOutcome {
    let cached = zone.fixture.zone.deployed().cloned();
    zone.fixture.zone.phased(command).unwrap();
    zone.publish();
    let survey = zone.survey();
    assert_eq!(
        gate_pair(&survey),
        Some(halted),
        "the survey ahead of the deciding phase publishes the halt"
    );
    assert_eq!(
        zone.fixture.zone.deployed().cloned(),
        cached,
        "the survey ahead of the deciding phase decides nothing"
    );
    assert_eq!(zone.fixture.zone.gate().unwrap().halt(), halted.1);
    zone.actuated(survey);
    let decided = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(decided.decisions, [Decision::Accepted]);
    assert_eq!(
        zone.fixture.zone.gate().unwrap().halt(),
        None,
        "the deciding phase ends the halt"
    );
    zone.publish();
    let survey = zone.survey();
    assert_eq!(
        gate_pair(&survey),
        Some((decided.state, decided.reason)),
        "the next whole survey publishes the gate behind the decision"
    );
    assert_eq!(
        zone.fixture.zone.deployed(),
        Some(&decided),
        "the next whole survey keeps the outcome that holds the decision"
    );
    zone.actuated(survey);
    assert_eq!(zone.fixture.zone.deployed().unwrap().decisions, []);
    assert_eq!(zone.fixture.zone.gate().unwrap().halt(), None);
    decided
}

#[test]
fn a_survey_publishes_the_halt_ahead_of_the_phase_that_decides_a_resume_and_the_next_publishes_the_resumed_gate()
 {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let halted = zone.latch_and_abandon();
    let decided = decided_over_a_halt(&mut zone, resumption(), halted);
    assert_eq!(
        (decided.state, decided.reason),
        (State::Idle, Some(Reason::NoWave))
    );
    assert_eq!(decided.admitted, []);
}

#[test]
fn a_survey_publishes_the_halt_ahead_of_the_phase_that_decides_a_rollback_and_the_next_publishes_the_admitting_gate()
 {
    let (mut zone, _) = reporting_old();
    let halted = zone.latch_and_abandon();
    let sent = zone.requests().len();
    let rollback = rollback_of(zone.owner_color());
    let decided = decided_over_a_halt(&mut zone, rollback, halted);
    assert_eq!((decided.state, decided.reason), (State::Admitting, None));
    let admitted: Vec<_> = decided.admitted.iter().map(|action| action.host).collect();
    assert_eq!(admitted, [host(OWNER)]);
    let requests = zone.requests();
    assert_eq!(requests.len(), sent + 1);
    assert_eq!(requests[sent].operation, decided.admitted[0].id);
}

#[test]
fn an_unread_survey_publishes_the_latched_halt_where_a_whole_survey_s_phase_reads_the_refused_rebuild()
 {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let halted = zone.latch();
    let twice = vec![
        (host(1), MoveId::new([7; 16])),
        (host(1), MoveId::new([8; 16])),
    ];
    let failed = (zone.fixture.zone).rebuild_deploy(Vec::new(), twice, None, zone.now_us);
    let conflict = crate::failover::rollout::RebuildError::Move(host(1));
    assert_eq!(failed, Some(Err(conflict)));
    let rebuilding = (State::Held, Some(Reason::Rebuilding));
    let outcome = |state: (State, Option<Reason>), decisions: Vec<Decision>, now_us: u64| {
        crate::failover::rollout::TickOutcome {
            details: vec![None; decisions.len()],
            decisions,
            admitted: Vec::new(),
            state: state.0,
            reason: state.1,
            hold_alarm: false,
            abandoned: Vec::new(),
            now_us,
        }
    };
    let held = |zone: &Zone| {
        let gate = zone.fixture.zone.gate().unwrap();
        (gate.halt(), gate.rebuilt())
    };
    let unknown = Command::Abandon {
        id: ExitOperation::new([9; 16]).unwrap(),
    };
    let refused = vec![Decision::Refused(Reason::Rebuilding)];
    zone.step();
    zone.fixture.zone.command(unknown).unwrap();
    let whole = zone.step();
    assert_eq!(
        gate_pair(&whole),
        Some(rebuilding),
        "a whole survey publishes the reading of the phase ahead of it"
    );
    let phase = outcome(rebuilding, refused, zone.now_us - 10 * S);
    assert_eq!(zone.fixture.zone.deployed(), Some(&phase));
    assert_eq!(held(&zone), (halted.1, false));

    let unread = zone.unread();
    assert_eq!(
        gate_pair(&unread),
        Some(halted),
        "an unread survey publishes the halt the gate holds"
    );
    let refreshed = outcome(halted, Vec::new(), zone.now_us - 10 * S);
    assert_eq!(
        zone.fixture.zone.deployed(),
        Some(&refreshed),
        "an unread survey replaces the cached outcome"
    );
    assert_eq!(held(&zone), (halted.1, false));

    let whole = zone.step();
    assert_eq!(
        gate_pair(&whole),
        Some(halted),
        "the next whole survey publishes the outcome the unread survey cached"
    );
    let phase = outcome(rebuilding, Vec::new(), zone.now_us - 10 * S);
    assert_eq!(zone.fixture.zone.deployed(), Some(&phase));
    assert_eq!(held(&zone), (halted.1, false));
    let whole = zone.step();
    assert_eq!(gate_pair(&whole), Some(rebuilding));
}

#[test]
fn a_row_restored_over_a_latched_halt_or_a_reopen_s_carried_halt_is_sent_only_behind_a_resume() {
    for reopened in [false, true] {
        let mut zone = Zone::new();
        zone.open(100);
        zone.rebuild(Vec::new());
        let halted = zone.latch_and_abandon();
        if reopened {
            zone.open(101);
            let gate = zone.fixture.zone.gate().unwrap();
            assert_eq!((gate.halt(), gate.rebuilt()), (halted.1, false));
        }
        let record = zone.record();
        let row = crate::failover::rollout::Action {
            id: ExitOperation::new([8; 16]).unwrap(),
            host: host(OWNER),
            shard: (record.shard, record.generation, record.attempts),
            volume: record.active,
            kind: crate::failover::rollout::ActionKind::Transfer {
                target: host(TARGET),
            },
            seen: Some(([1; 16], 1)),
            admitted_us: zone.now_us,
            retry: 0,
            saved: record.checkpoint.is_some(),
        };
        let sent = zone.requests().len();
        zone.rebuild(vec![row]);
        let gate = zone.fixture.zone.gate().unwrap();
        assert_eq!(
            (gate.halt(), gate.rebuilt()),
            (halted.1, true),
            "reopened {reopened}"
        );
        let restored: Vec<_> = gate.unreleased().map(|action| action.id).collect();
        assert_eq!(restored, [row.id], "reopened {reopened}");
        for tick in 0..3 {
            zone.step();
            let outcome = zone.fixture.zone.deployed().unwrap();
            let at = format!("reopened {reopened}, tick {tick}");
            assert_eq!((outcome.state, outcome.reason), halted, "{at}");
            assert_eq!(zone.fixture.zone.gate().unwrap().halt(), halted.1, "{at}");
            assert_eq!(
                (zone.unreleased(), zone.requests().len()),
                (1, sent),
                "{at}: the halted gate holds the restored row and sends no request of it"
            );
        }
        zone.fixture.zone.phased(resumption()).unwrap();
        zone.step();
        let outcome = zone.fixture.zone.deployed().unwrap();
        assert_eq!(outcome.decisions, [Decision::Accepted]);
        assert_eq!(
            (outcome.state, outcome.reason),
            (State::Verifying, None),
            "reopened {reopened}"
        );
        assert_eq!(zone.fixture.zone.gate().unwrap().halt(), None);
        let requests = zone.requests();
        assert_eq!(
            (zone.unreleased(), requests.len()),
            (1, sent + 1),
            "reopened {reopened}"
        );
        assert_eq!(requests[sent].operation, row.id);
    }
}

fn padded_rollback(color: Color, formats: usize) -> Command {
    let mut command = rollback_of(color);
    if let Command::Rollback { release, .. } = &mut command {
        let set = crate::failover::rollout::FormatSet::current();
        release.formats.extend(vec![([0x33; 32], set); formats]);
    }
    command
}

#[test]
fn a_rollback_refused_oversized_and_a_resume_refused_full_or_closed_reach_no_phase_and_keep_the_halt()
 {
    use crate::failover::zone_loop::deploy::COMMANDS_MAX;
    use crate::failover::zone_loop::directory::MAX_HOSTS;
    let mut closed = Zone::new();
    for command in [resumption(), rollback_of(closed.owner_color())] {
        assert_eq!(
            closed.fixture.zone.phased(command),
            Err(CommandRefusal::Closed)
        );
    }
    let survey = closed.step();
    assert_eq!(gate_pair(&survey), None);
    assert_eq!(closed.fixture.zone.deployed(), None);

    let halt_of = |zone: &Zone| zone.fixture.zone.gate().unwrap().halt();
    let read = |zone: &Zone| {
        let outcome = zone.fixture.zone.deployed().unwrap();
        (outcome.state, outcome.reason)
    };
    let (mut zone, _) = reporting_old();
    let halted = zone.latch_and_abandon();
    let color = zone.owner_color();
    let oversized = padded_rollback(color, MAX_HOSTS);
    assert_eq!(
        zone.fixture.zone.phased(oversized),
        Err(CommandRefusal::Oversized)
    );
    zone.step();
    assert_eq!(
        zone.fixture.zone.deployed().unwrap().decisions,
        [],
        "the phase behind the oversized rollback decides nothing"
    );
    assert_eq!((read(&zone), halt_of(&zone)), (halted, halted.1));

    let unknown = Command::Abandon {
        id: ExitOperation::new([9; 16]).unwrap(),
    };
    for _ in 0..COMMANDS_MAX {
        zone.fixture.zone.command(unknown.clone()).unwrap();
    }
    assert_eq!(
        zone.fixture.zone.phased(resumption()),
        Err(CommandRefusal::Full)
    );
    zone.step();
    assert_eq!(
        zone.fixture.zone.deployed().unwrap().decisions,
        vec![Decision::Refused(Reason::Unknown); COMMANDS_MAX],
        "the phase decides each queued command and holds no decision of the refused resume"
    );
    assert_eq!((read(&zone), halt_of(&zone)), (halted, halted.1));

    let bounded = padded_rollback(color, MAX_HOSTS - 1);
    assert_eq!(zone.fixture.zone.phased(bounded), Ok(()));
    zone.step();
    assert_eq!(
        zone.fixture.zone.deployed().unwrap().decisions,
        [Decision::Accepted]
    );
    assert_eq!(
        (read(&zone), halt_of(&zone)),
        ((State::Admitting, None), None)
    );
}

#[test]
fn a_reopen_over_a_latched_halt_admits_no_second_restart_under_an_identity_the_replaced_gate_abandoned()
 {
    let halt_of = |zone: &Zone| zone.fixture.zone.gate().unwrap().halt();
    let (mut zone, _) = reporting_old();
    let ticks = zone.rolled_back(&[], 2);
    assert_eq!(ticks[0].admitted(), [OWNER]);
    let restart = ticks[0].outcome.admitted[0];
    for _ in 0..70 {
        zone.step();
    }
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!(
        (outcome.state, outcome.reason, halt_of(&zone)),
        (halted.0, halted.1, halted.1)
    );
    let abandon = Command::Abandon { id: restart.id };
    zone.fixture.zone.command(abandon.clone()).unwrap();
    zone.step();
    let abandoned = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    assert_eq!((zone.unreleased(), halt_of(&zone)), (0, halted.1));

    zone.open(101);
    zone.rebuild(Vec::new());
    assert_eq!(halt_of(&zone), halted.1);
    let mut renewed = rollback_of(zone.owner_color());
    if let Command::Rollback { authorization, .. } = &mut renewed {
        authorization.until_us = u64::MAX;
    }
    zone.fixture.zone.phased(renewed).unwrap();
    zone.fixture.zone.command(abandon).unwrap();
    let decided = zone.tick_with(&[]);
    assert_eq!(
        decided.outcome.decisions,
        [Decision::Accepted, Decision::Accepted],
        "the new gate installs the renewed rollback and answers the abandon from the row it kept"
    );
    assert_eq!(
        (decided.admitted(), zone.unreleased(), halt_of(&zone)),
        (Vec::new(), 0, None),
        "the installed wave admits no restart under the abandoned identity"
    );
}

/// A restart stands unreleased when the gate halts `ProgressUnverified`, and the log the controller hands the
/// reopened phase leaves it out. The rebuild ends the restart as its `Abandon` would and keeps the row: the gate
/// holds no unreleased action, a copy of that `Abandon` answers `Accepted` behind a renewed `Rollback`, the wave
/// admits no second restart under the identity, and the loop sends no request. A rebuild that deletes the row
/// answers the `Abandon` `Refused` with `unknown` and admits the restart again.
#[test]
fn a_reopen_over_a_latched_halt_abandons_a_restart_that_the_rebuild_s_log_leaves_out() {
    let halt_of = |zone: &Zone| zone.fixture.zone.gate().unwrap().halt();
    let (mut zone, _) = reporting_old();
    let ticks = zone.rolled_back(&[], 2);
    assert_eq!(ticks[0].admitted(), [OWNER]);
    let restart = ticks[0].outcome.admitted[0];
    for _ in 0..70 {
        zone.step();
    }
    let halted = Some(Reason::ProgressUnverified);
    assert_eq!((zone.unreleased(), halt_of(&zone)), (1, halted));
    let sent = zone.requests().len();

    zone.open(101);
    zone.rebuild(Vec::new());
    assert_eq!(
        (zone.unreleased(), halt_of(&zone)),
        (0, halted),
        "the rebuild ends the restart that its log leaves out and keeps the halt"
    );
    let mut renewed = rollback_of(zone.owner_color());
    if let Command::Rollback { authorization, .. } = &mut renewed {
        authorization.until_us = u64::MAX;
    }
    let abandon = Command::Abandon { id: restart.id };
    zone.fixture.zone.phased(renewed).unwrap();
    zone.fixture.zone.command(abandon).unwrap();
    let decided = zone.tick_with(&[]);
    assert_eq!(
        decided.outcome.decisions,
        [Decision::Accepted, Decision::Accepted],
        "the gate installs the renewed rollback and answers the abandon from the row it kept"
    );
    assert_eq!(
        (decided.admitted(), zone.unreleased(), halt_of(&zone)),
        (Vec::new(), 0, None),
        "the installed wave admits no restart under the identity that the log left out"
    );
    let requests = zone.requests();
    let cancel = cancel_identity(restart.id);
    assert_eq!(requests.len(), sent + 1);
    assert_eq!(requests[sent].operation, cancel);
    let own = Kind::Transfer {
        target: restart.host,
    };
    assert_eq!(
        (requests[sent].kind, requests[sent].deadline_us),
        (own, NonZeroU32::MIN)
    );
    let (shard, generation, attempts) = restart.shard;
    assert_eq!(
        (requests[sent].owner, requests[sent].shard),
        (restart.host, shard)
    );
    assert_eq!(
        (requests[sent].generation, requests[sent].attempts),
        (generation, attempts)
    );
}

/// The phase stands open under a host cap of two and no spacing when a restart's progress bound latches a halt
/// over its unsettled wave. A reopen under a wider spacing would keep that gate with state that does not fit the
/// new bounds: the loop refuses it `Unfit` with `Spacing` and leaves the phase as it stood. The gate stays
/// rebuilt with its halt and unreleased restart. The loop actuates the pre-refusal survey.
/// The gate decides the queued `Abandon`.
#[test]
fn a_reopen_under_bounds_that_a_halted_gate_s_state_does_not_fit_is_refused_and_leaves_the_phase() {
    let halt_of = |zone: &Zone| zone.fixture.zone.gate().unwrap().halt();
    let bounds = |hosts: u32, handoffs: u32, spacing_us: u64| {
        Bounds::new(
            hosts,
            handoffs,
            10 * S,
            600 * S,
            300 * S,
            30 * S,
            spacing_us,
            u64::MAX,
        )
        .unwrap()
    };
    let gate = StandbyGate::qualified();
    let (mut zone, _) = reporting_old();
    let widened = (zone.fixture.zone).open_served(&gate, bounds(2, 3, 0), deadline(), 101);
    assert_eq!(
        widened,
        Ok(()),
        "a reopen over a gate with no halt takes any bounds"
    );
    zone.rebuild(Vec::new());
    let ticks = zone.rolled_back(&[], 2);
    assert_eq!(ticks[0].admitted(), [OWNER]);
    let restart = ticks[0].outcome.admitted[0];
    for _ in 0..70 {
        zone.step();
    }
    let halted = Some(Reason::ProgressUnverified);
    assert_eq!((zone.unreleased(), halt_of(&zone)), (1, halted));

    zone.publish();
    let standing = zone.survey();
    let abandon = Command::Abandon { id: restart.id };
    zone.fixture.zone.command(abandon).unwrap();
    let refusals = [bounds(2, 3, 1), bounds(1, 3, 0), bounds(2, 2, 0)]
        .map(|to| (zone.fixture.zone).open_served(&gate, to, deadline(), 102));
    assert_eq!(
        refusals,
        [Reason::Spacing, Reason::HostCap, Reason::HandoffCap]
            .map(|bound| Err(OpenRefusal::Unfit(bound))),
        "a wider spacing, a lower host cap and a lower handoff cap over the unreleased restart"
    );
    let kept = zone.fixture.zone.gate().unwrap();
    assert_eq!(
        (kept.rebuilt(), kept.unreleased().count(), kept.halt()),
        (true, 1, halted),
        "the refused reopen leaves the gate rebuilt, with its row and its halt"
    );
    zone.actuated(standing);
    let decided = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(
        (decided.decisions, zone.unreleased()),
        (vec![Decision::Accepted], 0),
        "the survey taken ahead of the refusal is actuated, and the gate decides the queued abandon"
    );
    let lower = (zone.fixture.zone).open_served(&gate, bounds(1, 3, 0), deadline(), 102);
    assert_eq!(
        lower,
        Err(OpenRefusal::Unfit(Reason::HostCap)),
        "a host cap below the gate's own is refused over its unsettled wave"
    );
    let own = (zone.fixture.zone).open_served(&gate, bounds(2, 3, 0), deadline(), 102);
    let reopened = zone.fixture.zone.gate().unwrap();
    assert_eq!(
        (own, reopened.rebuilt(), reopened.halt()),
        (Ok(()), false, halted),
        "the gate's own bounds are taken, and the reopen keeps the gate in its rebuild wait"
    );
}

#[test]
fn a_copy_that_its_owner_refused_is_sent_again_and_its_restart_verifies_behind_the_second_copy() {
    #[derive(Debug, Clone, Copy)]
    enum Refused {
        Silently,
        Rolling,
        Recovering,
    }
    for refused in [Refused::Silently, Refused::Rolling, Refused::Recovering] {
        let mut zone = Zone::new();
        for number in 1..=zone.fixture.hosts {
            zone.fixture.digests.insert(number, OLD);
        }
        zone.open(100);
        zone.rebuild(Vec::new());
        zone.step();
        zone.fixture.zone.phased(zone.start()).unwrap();
        zone.step();
        zone.step();
        assert_eq!(zone.requests().len(), 1, "{refused:?}: the first copy");
        let record = zone.record();
        let rolling = VolumeEntry {
            roll_active: Some(true),
            volume_state: Some(VolumeState::Retired),
            ..entry(
                volume(2).as_str(),
                2,
                record.generation.get(),
                record.attempts,
            )
        };
        match refused {
            Refused::Silently => {}
            Refused::Rolling => zone.sibling = Some(rolling),
            Refused::Recovering => zone.serving = Serving::Recovering,
        }
        for _ in 0..4 {
            zone.step();
        }
        let held = matches!(refused, Refused::Rolling | Refused::Recovering);
        let copies = if held { 1 } else { 3 };
        assert_eq!(zone.requests().len(), copies, "{refused:?}");
        (zone.sibling, zone.serving) = (None, Serving::Serving);
        for _ in 0..2 {
            zone.step();
        }
        let requests = zone.requests();
        assert!(requests.len() > copies, "{refused:?}: a further copy");
        let (first, last) = (requests[0], requests[requests.len() - 1]);
        assert_eq!(last.operation, first.operation, "{refused:?}");
        assert!(last.sequence > first.sequence, "{refused:?}");
        let admitted = (
            Kind::Restart,
            host(OWNER),
            record.shard,
            record.generation,
            record.attempts,
        );
        for (copy, request) in requests.iter().enumerate() {
            let bound = (
                request.kind,
                request.owner,
                request.shard,
                request.generation,
                request.attempts,
            );
            assert_eq!(
                bound, admitted,
                "{refused:?}: copy {copy} names the admitted restart of the owner's tenure"
            );
        }
        zone.restart_owner();
        for _ in 0..3 {
            zone.step();
        }
        assert_eq!(zone.unreleased(), 0, "{refused:?}: the restart verifies");
    }
}

#[test]
fn a_resume_that_the_gate_has_read_ends_the_resend_of_its_operation_on_that_gate_and_its_successor()
{
    let operation = ExitOperation::new([7; 16]).unwrap();
    let copies = |zone: &Zone| {
        let requests = zone.requests();
        let named = requests.iter().filter(|copy| copy.operation == operation);
        named.count()
    };
    let held = |zone: &Zone| {
        let outcome = zone.fixture.zone.deployed().unwrap();
        (outcome.state, outcome.reason)
    };
    let resumed = (State::Held, Some(Reason::Resumed));
    let patient = Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 400 * S, 0, u64::MAX).unwrap();
    let gate = StandbyGate::qualified();
    let mut zone = Zone::new();
    let opened = (zone.fixture.zone).open_served(&gate, patient, deadline(), 100);
    assert_eq!(opened, Ok(()));
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    assert_eq!(copies(&zone), 1, "the first copy");
    zone.exit = Some(operation);
    zone.exit_status = ExitStatus::Resumed(Resume::Deadline);
    zone.step();
    assert_eq!(held(&zone), resumed);
    zone.exit = None;
    for tick in 0..8 {
        zone.step();
        assert_eq!(
            (copies(&zone), held(&zone), zone.unreleased()),
            (1, resumed, 1),
            "tick {tick} behind the resume: the owner's report names the operation no longer"
        );
    }
    let phase = zone.fixture.zone.gate().unwrap();
    let log: Vec<_> = phase.unreleased().copied().collect();
    assert!(phase.resumed(log[0].id));
    let handed = zone.fixture.zone.handover().unwrap();
    let opened = (zone.fixture.zone).open_served(&gate, patient, deadline(), 101);
    assert_eq!(opened, Ok(()));
    let rebuilt = (zone.fixture.zone).rebuild_deploy(log, Vec::new(), handed, zone.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    for tick in 0..8 {
        zone.step();
        assert_eq!(
            (copies(&zone), held(&zone), zone.unreleased()),
            (1, resumed, 1),
            "tick {tick} of the successor, which took the resume from the handover"
        );
    }
}

#[test]
fn a_seeded_gate_behind_a_refused_rebuild_hands_on_the_abandon_it_accepts() {
    let mut zone = Zone::new();
    let read = |zone: &Zone| {
        (
            zone.fixture.zone.rebuilt(),
            zone.fixture.zone.handover().is_some(),
        )
    };
    assert_eq!(
        read(&zone),
        (None, false),
        "a closed phase gives no reading"
    );
    zone.open(100);
    assert_eq!(
        read(&zone),
        (Some(false), false),
        "a gate ahead of its first rebuild hands on nothing"
    );
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let action = zone.fixture.zone.deployed().unwrap().admitted[0];
    let twice = vec![
        (host(1), MoveId::new([7; 16])),
        (host(1), MoveId::new([8; 16])),
    ];
    let failed = (zone.fixture.zone).rebuild_deploy(Vec::new(), twice, None, zone.now_us);
    assert!(matches!(failed, Some(Err(_))), "{failed:?}");
    let abandon = Command::Abandon { id: action.id };
    zone.fixture.zone.command(abandon).unwrap();
    zone.step();
    let decided = zone.fixture.zone.deployed().unwrap().decisions.clone();
    assert_eq!(decided, [Decision::Accepted]);
    assert_eq!(zone.fixture.zone.handover().unwrap().abandoned(), [action]);
    assert_eq!(
        read(&zone),
        (Some(false), true),
        "the read of the rebuild wait tells the refused rebuild beside the record the gate hands on"
    );
    zone.rebuild(Vec::new());
    assert_eq!(read(&zone), (Some(true), true));
    assert_eq!(zone.fixture.zone.handover().unwrap().abandoned(), [action]);
}

#[test]
fn a_reopen_over_a_latched_halt_reads_as_a_rebuild_wait_and_hands_on_the_rows_it_keeps() {
    let (mut zone, _) = reporting_old();
    let ticks = zone.rolled_back(&[], 2);
    let restart = ticks[0].outcome.admitted[0];
    for _ in 0..70 {
        zone.step();
    }
    let halted = Some(Reason::ProgressUnverified);
    assert_eq!(zone.fixture.zone.gate().unwrap().halt(), halted);
    zone.fixture
        .zone
        .command(Command::Abandon { id: restart.id })
        .unwrap();
    zone.step();
    assert_eq!(zone.fixture.zone.rebuilt(), Some(true));
    let read = |zone: &Zone| {
        let members = zone.fixture.zone.gate().unwrap().members();
        (zone.fixture.zone.rebuilt(), members)
    };
    let (_, before) = read(&zone);
    let ended = (before.as_ref()).and_then(|owed| owed.canary.as_ref());
    assert_eq!(
        ended.map(|canary| (canary.action.id, canary.abandoned)),
        Some((restart.id, true)),
        "the abandoned restart is its release's canary in the record"
    );

    zone.open(101);
    assert_eq!(
        read(&zone),
        (Some(false), before.clone()),
        "the kept gate stands in its rebuild wait and holds what the replaced gate held"
    );
    zone.rebuild(Vec::new());
    assert_eq!(read(&zone), (Some(true), before));
}

const EXPIRY: u64 = 1 << 50;

fn start_until(color: Color, sets: [FormatSet; 2], until_us: u64) -> Command {
    use crate::failover::rollout::{Authorization, Release, Wave};
    Command::Start {
        order: mint(),
        authorization: Authorization {
            wave: Wave { zone: ZONE, color },
            target: NEW,
            until_us,
        },
        release: Release {
            id: 1,
            target: NEW,
            configuration: [0x22; 32],
            policy: 1,
            colors: vec![color],
            formats: vec![(OLD, sets[0]), (NEW, sets[1])],
        },
    }
}

fn unread_sets() -> [FormatSet; 2] {
    let current = FormatSet::current();
    [reads_above(current), writes_above(current)]
}

fn reopened(sets: [FormatSet; 2]) -> Zone {
    let (mut zone, _) = reporting_old();
    let command = start_until(zone.owner_color(), sets, EXPIRY);
    gate_tests::with_plant(gate_tests::Plant::OwnBuildUnread, || {
        let (_, decisions, ..) = zone.decided(vec![command]);
        assert_eq!(decisions, [Decision::Accepted]);
        assert_eq!(zone.decided(Vec::new()).0, 1, "the first copy leaves");
    });
    let gate = zone.fixture.zone.gate().unwrap();
    let log = gate.unreleased().copied().collect::<Vec<_>>();
    assert_eq!(log.len(), 1);
    let handed = zone.fixture.zone.handover();
    zone.open(200);
    let rebuilt = (zone.fixture.zone).rebuild_deploy(log, Vec::new(), handed, zone.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    zone
}

#[test]
fn a_start_toward_a_target_whose_reports_this_build_cannot_read_installs_and_sends_nothing() {
    let (mut zone, _) = reporting_old();
    let command = start_until(zone.owner_color(), unread_sets(), EXPIRY);
    let refused = vec![Decision::Refused(Reason::Incompatible)];
    let idle = |decisions| (0, decisions, State::Idle, Some(Reason::NoWave));
    assert_eq!(zone.decided(vec![command]), idle(refused));
    let family = Family::Report;
    let details = &zone.fixture.zone.deployed().unwrap().details;
    assert_eq!(details[..], [Some(Detail::OwnReads { family })]);
    for _ in 0..4 {
        assert_eq!(zone.decided(Vec::new()), idle(vec![]));
    }
    assert!(zone.fixture.zone.gate().unwrap().members().is_none());
}

#[test]
fn a_reopened_phase_whose_build_cannot_read_the_installed_target_sends_no_copy_and_seals_the_hold()
{
    let mut zone = reopened(unread_sets());
    let held = |decisions| (1, decisions, State::Held, Some(Reason::OwnBuild));
    for _ in 0..4 {
        assert_eq!(zone.decided(Vec::new()), held(vec![]));
    }
    let renewal = start_until(zone.owner_color(), unread_sets(), EXPIRY + 1);
    let decisions = vec![Decision::Refused(Reason::Incompatible), Decision::Accepted];
    let commands = vec![renewal, resumption()];
    assert_eq!(zone.decided(commands), held(decisions));
    let part = zone.sealed();
    let sealed = (part.gate_state, part.gate_reason);
    assert_eq!(sealed, (Some(State::Held), Some(Reason::OwnBuild)));
    assert_eq!((zone.unreleased(), zone.requests().len()), (1, 1));
}

#[test]
fn a_reopened_phase_whose_build_reads_the_installed_target_sends_the_restored_action_s_copy() {
    let current = FormatSet::current();
    let mut zone = reopened([current, current]);
    let lapsed = (1, vec![], State::Held, Some(Reason::Authorization));
    assert_eq!(zone.decided(Vec::new()), lapsed);
    let renewal = start_until(zone.owner_color(), [current, current], EXPIRY + 1);
    let (sent, decisions, ..) = zone.decided(vec![renewal]);
    assert_eq!((sent, decisions), (2, vec![Decision::Accepted]));
    let [first, second] = zone.requests()[..] else {
        panic!("two copies");
    };
    assert_eq!(first.operation, second.operation);
    assert!(first.sequence < second.sequence);
}

const ADMITTED_ABOVE: &str =
    "a restart was admitted toward a target that writes a volume record this build cannot read";
const HELD_STORE: &str = "the zone's gate held store behind a volume record the target wrote";

fn volume_above() -> (u16, [FormatSet; 2]) {
    let current = FormatSet::current();
    let family = Family::VolumeRecord;
    let own = current.versions(family);
    let above = own.reads.1 + 1;
    let reads = (own.reads.0, above);
    let present = Versions {
        reads,
        writes: own.writes,
    };
    let target = Versions {
        reads,
        writes: (own.writes.0, above),
    };
    let sets = [present, target].map(|versions| with_row(current, family, versions));
    (u16::try_from(above).unwrap(), sets)
}

fn volume_above_failures() -> (Vec<&'static str>, Vec<Decision>, Vec<Option<Detail>>) {
    let (above, sets) = volume_above();
    let (mut zone, _) = reporting_old();
    let command = start_until(zone.owner_color(), sets, EXPIRY);
    let (_, decisions, ..) = zone.decided(vec![command]);
    let details = zone.fixture.zone.deployed().unwrap().details.clone();
    let mut failures = Vec::new();
    if zone.unreleased() > 0 {
        failures.push(ADMITTED_ABOVE);
        zone.decided(Vec::new());
        zone.restart_owner();
        let key = Key::Volume(zone.record().active);
        let stored = zone
            .fixture
            .store
            .0
            .borrow()
            .current(&key)
            .unwrap()
            .value
            .clone();
        let mut written = stored;
        written[4..6].copy_from_slice(&above.to_be_bytes());
        super::loss::overwrite(&zone.fixture.store, key, written);
    }
    let last = (0..3).map(|_| zone.decided(Vec::new())).last().unwrap();
    if (last.2, last.3) == (State::Held, Some(Reason::Store)) {
        failures.push(HELD_STORE);
    }
    (failures, decisions, details)
}

#[test]
fn a_start_toward_a_target_that_writes_a_volume_record_above_this_build_s_reads_is_refused() {
    let (failures, decisions, details) = volume_above_failures();
    assert_eq!(failures, [""; 0]);
    assert_eq!(decisions, [Decision::Refused(Reason::Incompatible)]);
    let family = Family::VolumeRecord;
    assert_eq!(details, [Some(Detail::OwnReads { family })]);
}

#[test]
fn control_own_build_unread_admits_toward_a_volume_record_above_and_the_zone_holds_store() {
    let plant = gate_tests::Plant::OwnBuildUnread;
    let (failures, decisions, _) = gate_tests::with_plant(plant, volume_above_failures);
    assert_eq!(decisions, [Decision::Accepted]);
    assert_eq!(failures, [ADMITTED_ABOVE, HELD_STORE]);
}

fn cancels_of(
    zone: &Zone,
    abandoned: ExitOperation,
) -> Vec<crate::failover::planned::PlannedRequest> {
    let cancel = cancel_identity(abandoned);
    let mut requests = zone.requests();
    requests.retain(|request| request.operation == cancel);
    requests
}

fn held_slots(zone: &Zone) -> Vec<(u64, ExitOperation)> {
    let outcome = zone.fixture.zone.deployed().unwrap();
    (outcome.abandoned.iter())
        .map(|action| (action.host.get(), action.id))
        .collect()
}

fn abandoned_handoff() -> (Zone, ExitOperation) {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    zone.step();
    assert_eq!(zone.requests().len(), 1);
    let id = ExitOperation::new([7; 16]).unwrap();
    zone.fixture.zone.command(Command::Abandon { id }).unwrap();
    zone.step();
    let outcome = zone.fixture.zone.deployed().unwrap();
    assert_eq!(outcome.decisions, [Decision::Accepted]);
    (zone, id)
}

#[test]
fn a_deploy_phase_whose_clock_reads_a_tick_past_its_survey_sends_no_request_behind_an_abandon() {
    let (mut zone, id) = abandoned_handoff();
    assert_eq!(cancels_of(&zone, id).len(), 1);
    let gate = StandbyGate::qualified();
    for _ in 0..4 {
        zone.publish();
        let survey = zone.survey();
        one_gate_answer(&zone.fixture.zone, &survey, zone.now_us);
        let clock = Stalled::new(zone.now_us, Some(zone.now_us + 10 * S));
        let world = &mut zone.fixture.world;
        (zone.fixture.zone)
            .actuate(&gate, &survey, clock, world)
            .unwrap();
        zone.now_us += 10 * S;
    }
    assert_eq!(cancels_of(&zone, id).len(), 1);
    assert_eq!(held_slots(&zone), [(OWNER, id)]);
    zone.step();
    assert_eq!(cancels_of(&zone, id).len(), 2);
}

#[test]
fn the_phase_that_decides_an_abandon_sends_the_owner_a_transfer_toward_itself_and_resends_it_until_an_end()
 {
    let (mut zone, id) = abandoned_handoff();
    let record = zone.record();
    assert_eq!(held_slots(&zone), [(OWNER, id)]);
    let sent = cancels_of(&zone, id);
    assert_eq!(sent.len(), 1);
    let own = Kind::Transfer {
        target: host(OWNER),
    };
    assert_eq!(
        (sent[0].kind, sent[0].sequence),
        (own, Sequence::of(100, 2))
    );
    assert_eq!(
        (sent[0].owner, sent[0].shard, sent[0].generation),
        (host(OWNER), record.shard, record.generation)
    );
    assert_eq!(
        (sent[0].attempts, sent[0].deadline_us),
        (record.attempts, NonZeroU32::MIN)
    );
    let mut copies = Vec::new();
    for _ in 0..6 {
        zone.step();
        copies.push(cancels_of(&zone, id).len());
        assert_eq!(held_slots(&zone), [(OWNER, id)]);
    }
    assert_eq!(copies, [1, 2, 2, 3, 3, 4]);
    let sequences: Vec<Sequence> = (cancels_of(&zone, id).iter())
        .map(|request| request.sequence)
        .collect();
    let counters = [2, 3, 4, 5].map(|counter| Sequence::of(100, counter));
    assert_eq!(sequences, counters);
    assert_eq!(zone.requests().len(), 5);

    zone.resume_in_place(cancel_identity(id));
    for _ in 0..6 {
        zone.step();
        assert_eq!(held_slots(&zone), []);
    }
    assert_eq!(zone.requests().len(), 5);
    let flight = |zone: &Zone| {
        let survey = zone.fixture.zone.gate().unwrap();
        survey.abandoned().count()
    };
    assert_eq!(flight(&zone), 0);
}

#[test]
fn a_cancel_request_the_owner_s_report_names_received_is_sent_no_second_time() {
    let (mut zone, id) = abandoned_handoff();
    zone.exit = Some(cancel_identity(id));
    zone.exit_status = ExitStatus::Received;
    for _ in 0..6 {
        zone.step();
        assert_eq!(held_slots(&zone), [(OWNER, id)]);
    }
    assert_eq!(cancels_of(&zone, id).len(), 1);
}

type End = fn(&mut Zone, ExitOperation);

fn owner_answers(zone: &mut Zone, id: ExitOperation) {
    zone.resume_in_place(cancel_identity(id));
}

fn owner_s_instance_ends(zone: &mut Zone, _: ExitOperation) {
    zone.instance_state(OWNER, InstanceState::Terminated);
    zone.silent.push(OWNER);
}

fn directory_s_instance_ends_beside_a_reporting_owner(zone: &mut Zone, _: ExitOperation) {
    zone.instance_state(OWNER, InstanceState::Terminated);
}

/// An abandoned handoff whose shard the directory then omits, with the owner in service and no end of the request
/// read: a removal sent while the directory listed the shard read `Busy`, and behind the directory's change the
/// phase sends no further cancel request.
fn omitted_beside_an_abandoned_handoff(name: &str) -> (Zone, ExitOperation, usize) {
    let (mut zone, id) = abandoned_handoff();
    let shard = zone.record().shard;
    let directory = zone.fixture.listing.as_ref().unwrap().version;
    let removal = Command::Removed { shard, directory };
    zone.fixture.zone.phased(removal).unwrap();
    zone.step();
    let listed = zone.fixture.zone.deployed().unwrap().clone();
    assert_eq!(
        listed.decisions,
        [Decision::Refused(Reason::Busy)],
        "{name}"
    );
    let sent = cancels_of(&zone, id).len();
    let listing = zone.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.shards.clear();
    zone.unlisted = true;
    for _ in 0..6 {
        let survey = zone.step();
        assert_eq!(held_slots(&zone), [(OWNER, id)], "{name}");
        assert_eq!(cancels_of(&zone, id).len(), sent, "{name}");
        let reading = survey.status().gate.as_ref().unwrap();
        let rows = (reading.abandoned.len(), reading.abandoned_rows);
        assert_eq!(rows, (1, 1), "{name}");
    }
    (zone, id, sent)
}

/// The ticks from `write` to the first outcome that lists no abandoned action, up to `most`.
fn ticks_to_the_end(zone: &mut Zone, most: usize) -> Option<usize> {
    (1..=most).find(|_| {
        zone.step();
        held_slots(zone).is_empty()
    })
}

#[test]
fn a_removal_ahead_of_a_request_s_end_reads_busy_and_an_omitted_shard_s_action_ends_by_its_owner() {
    let ends: [(&str, End, bool); 2] = [
        ("the owner answered", owner_answers, true),
        (
            "the owner's instance terminated",
            owner_s_instance_ends,
            false,
        ),
    ];
    for (name, end, at_once) in ends {
        let (mut zone, id, sent) = omitted_beside_an_abandoned_handoff(name);
        end(&mut zone, id);
        let ticks = ticks_to_the_end(&mut zone, 40).expect(name);
        assert_eq!(ticks == 1, at_once, "{name}: {ticks} ticks");
        let survey = zone.step();
        let reading = survey.status().gate.as_ref().unwrap();
        assert_eq!(reading.abandoned, [], "{name}");
        assert_eq!(cancels_of(&zone, id).len(), sent, "{name}");
    }
}

#[test]
fn a_terminated_directory_instance_ends_no_action_of_an_owner_that_still_reports() {
    let name = "the owner reports beside a terminated directory instance";
    let (mut zone, id, _) = omitted_beside_an_abandoned_handoff(name);
    directory_s_instance_ends_beside_a_reporting_owner(&mut zone, id);
    assert_eq!(ticks_to_the_end(&mut zone, 40), None);
    assert_eq!(held_slots(&zone), [(OWNER, id)]);
}

#[test]
fn the_cancel_request_goes_out_under_a_latched_halt_while_no_command_arrives() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let halted = zone.latch();
    let id = ExitOperation::new([7; 16]).unwrap();
    zone.fixture.zone.command(Command::Abandon { id }).unwrap();
    let mut copies = Vec::new();
    for _ in 0..5 {
        zone.step();
        let outcome = zone.fixture.zone.deployed().unwrap();
        assert_eq!((outcome.state, outcome.reason), halted);
        copies.push(cancels_of(&zone, id).len());
    }
    assert_eq!(copies, [1, 1, 2, 2, 3]);
    assert_eq!(held_slots(&zone), [(OWNER, id)]);
}

#[test]
fn a_successor_that_takes_the_record_holds_the_abandoned_slot_and_sends_the_cancel_request_itself()
{
    let (mut zone, id) = abandoned_handoff();
    let handed = zone.fixture.zone.handover();
    assert!(handed.is_some());
    zone.open(200);
    let rebuilt = (zone.fixture.zone).rebuild_deploy(Vec::new(), Vec::new(), handed, zone.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    let before = cancels_of(&zone, id).len();
    zone.step();
    assert_eq!(held_slots(&zone), [(OWNER, id)]);
    let sent = cancels_of(&zone, id);
    assert_eq!(sent.len(), before + 1);
    assert_eq!(sent[before].sequence, Sequence::of(200, 1));
    zone.fixture.zone.command(zone.handoff(8)).unwrap();
    zone.step();
    let busy = zone.fixture.zone.deployed().unwrap();
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
    zone.resume_in_place(cancel_identity(id));
    zone.fixture.zone.command(zone.handoff(8)).unwrap();
    zone.step();
    let freed = zone.fixture.zone.deployed().unwrap();
    assert!(matches!(freed.decisions[..], [Decision::Admitted(_)]));
    assert_eq!(held_slots(&zone), []);
}

#[test]
fn a_tenure_that_shows_no_mark_keeps_its_slot_published_until_the_owner_s_restart_moves_the_record()
{
    let (mut zone, id) = abandoned_handoff();
    for _ in 0..8 {
        zone.step();
        assert_eq!(held_slots(&zone), [(OWNER, id)]);
    }
    zone.fixture.zone.command(zone.handoff(8)).unwrap();
    zone.step();
    let busy = zone.fixture.zone.deployed().unwrap();
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
    let sent = zone.requests().len();
    zone.restart_owner();
    let build = zone.fixture.digests[&TARGET];
    zone.fixture.digests.insert(OWNER, build);
    zone.serving = Serving::Recovering;
    for _ in 0..2 {
        zone.step();
        assert_eq!(held_slots(&zone), [(OWNER, id)]);
    }
    zone.serving = Serving::Serving;
    zone.step();
    assert_eq!(held_slots(&zone), []);
    assert_eq!(zone.requests().len(), sent);
    zone.fixture.zone.command(zone.handoff(9)).unwrap();
    zone.step();
    let freed = zone.fixture.zone.deployed().unwrap();
    assert!(matches!(freed.decisions[..], [Decision::Admitted(_)]));
}

#[test]
fn a_survey_plans_no_designation_beside_an_abandoned_action_whose_end_the_gate_has_not_read() {
    for taking in [false, true] {
        let mut cell = Actuated::new(6, 1);
        let gate = StandbyGate::qualified();
        let opened = cell.zone.open_served(&gate, gate_bounds(), deadline(), 100);
        assert_eq!(opened, Ok(()));
        let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
        assert_eq!(rebuilt, Some(Ok(())));
        let planned = cell.planned(|step| matches!(step, Step::Designate { .. }));
        let record = cell.shard(1);
        let named = (planned.plan().steps.iter())
            .find_map(|step| match *step {
                Step::Designate { host, .. } => Some(host),
                _ => None,
            })
            .expect("a planned designation");
        let third = (1..=6)
            .map(host)
            .find(|at| *at != named && *at != record.owner && Some(*at) != record.standby)
            .unwrap();
        let (from, to) = match taking {
            true => (third, named),
            false => (named, record.owner),
        };
        let row = crate::failover::rollout::Action {
            id: ExitOperation::new([8; 16]).unwrap(),
            host: from,
            shard: (record.shard, record.generation, record.attempts),
            volume: record.active,
            kind: crate::failover::rollout::ActionKind::Transfer { target: to },
            seen: Some(([1; 16], 1)),
            admitted_us: cell.now_us,
            retry: 0,
            saved: record.checkpoint.is_some(),
        };
        let restored = (cell.zone).rebuild_deploy(vec![row], Vec::new(), None, cell.now_us);
        assert_eq!(restored, Some(Ok(())));
        let designated = |survey: &Survey| {
            let designates =
                |step: &Step| matches!(*step, Step::Designate { host, .. } if host == named);
            survey.plan().steps.iter().any(designates)
        };
        let draining = Exit {
            operation: ExitOperation::new([9; 16]).unwrap(),
            status: ExitStatus::Draining,
        };
        cell.zone.command(Command::Abandon { id: row.id }).unwrap();
        let unreleased = turn_over(&mut cell, Some((1, draining)));
        assert!(!designated(&unreleased), "{taking}");
        let held = cell.zone.gate().unwrap();
        assert_eq!(
            (held.unreleased().count(), held.abandoned().count()),
            (0, 1),
            "{taking}"
        );
        let abandoned = surveyed_with(&mut cell, Some(draining));
        assert!(
            !designated(&abandoned),
            "{taking}: {:?}",
            abandoned.plan().steps
        );
        let alone = surveyed_with(&mut cell, None);
        assert!(designated(&alone), "{taking}: {:?}", alone.plan().steps);
    }
}

#[test]
fn the_phase_sends_one_cancel_request_a_tenure_until_the_gate_reads_its_end() {
    let mut zone = Zone::new();
    zone.open(100);
    let record = zone.record();
    let row = |id: u8| crate::failover::rollout::Action {
        id: ExitOperation::new([id; 16]).unwrap(),
        host: host(OWNER),
        shard: (record.shard, record.generation, record.attempts),
        volume: record.active,
        kind: crate::failover::rollout::ActionKind::Transfer {
            target: host(TARGET),
        },
        seen: Some(([1; 16], 1)),
        admitted_us: zone.now_us,
        retry: 0,
        saved: record.checkpoint.is_some(),
    };
    let (first, second) = (row(7), row(8));
    zone.rebuild(vec![first, second]);
    for action in [first, second] {
        let abandon = Command::Abandon { id: action.id };
        zone.fixture.zone.command(abandon).unwrap();
    }
    let sent = |zone: &Zone| {
        let first = cancels_of(zone, first.id).len();
        (first, cancels_of(zone, second.id).len())
    };
    zone.step();
    assert_eq!(held_slots(&zone), [(OWNER, first.id), (OWNER, second.id)]);
    assert_eq!(sent(&zone), (1, 0));
    for _ in 0..4 {
        zone.step();
    }
    assert_eq!(sent(&zone), (3, 0));
    zone.resume_in_place(cancel_identity(first.id));
    zone.step();
    assert_eq!(held_slots(&zone), [(OWNER, second.id)]);
    assert_eq!(sent(&zone), (3, 1));
    zone.resume_in_place(cancel_identity(second.id));
    zone.step();
    assert_eq!(held_slots(&zone), []);
    assert_eq!(sent(&zone), (3, 1));
}

#[test]
fn a_whole_survey_ahead_of_the_first_deploy_phase_publishes_the_gate_as_it_stands() {
    use crate::failover::rollout::{Action, ActionKind, GateReading};
    let mut zone = Zone::new();
    zone.open(100);
    let record = zone.record();
    let row = Action {
        id: ExitOperation::new([8; 16]).unwrap(),
        host: host(OWNER),
        shard: (record.shard, record.generation, record.attempts),
        volume: record.active,
        kind: ActionKind::Transfer {
            target: host(TARGET),
        },
        seen: Some(([1; 16], 1)),
        admitted_us: zone.now_us,
        retry: 0,
        saved: record.checkpoint.is_some(),
    };
    let moved = (host(BYSTANDER), MoveId::new([1; 16]));
    let rebuilt = (zone.fixture.zone).rebuild_deploy(vec![row], vec![moved], None, zone.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    zone.publish();
    let survey = zone.survey();
    let standing = GateReading {
        state: State::Held,
        reason: Some(Reason::Rebuilding),
        hold_alarm: false,
        unreleased: 1,
        transfers: 1,
        moves: 1,
        rebuilt: true,
        halt: None,
        abandoned: Vec::new(),
        abandoned_omitted: 0,
        abandoned_rows: 0,
        release: None,
    };
    assert_eq!(survey.status().gate, Some(standing));
    assert_eq!(zone.fixture.zone.deployed(), None);
}

#[test]
fn the_gate_holds_each_action_of_a_phase_whose_outcome_an_unread_survey_displaced() {
    let closed = Zone::new();
    assert!(closed.fixture.zone.unreleased().is_none());
    for wave in [false, true] {
        let mut zone = Zone::new();
        for number in 1..=zone.fixture.hosts {
            zone.fixture.digests.insert(number, OLD);
        }
        zone.open(100);
        zone.rebuild(Vec::new());
        zone.step();
        let command = match wave {
            true => zone.start(),
            false => zone.handoff(7),
        };
        zone.fixture.zone.phased(command).unwrap();
        zone.step();
        let phase = zone.fixture.zone.deployed().unwrap().clone();
        assert_eq!(phase.decisions.len(), 1, "wave {wave}");
        assert_eq!(phase.admitted.len(), 1, "wave {wave}: {phase:?}");
        for tick in 0..5 {
            zone.unread();
            let displaced = zone.fixture.zone.deployed().unwrap();
            let read = (displaced.decisions.len(), displaced.admitted.len());
            assert_eq!(read, (0, 0), "wave {wave}, tick {tick}");
            let held = zone.fixture.zone.unreleased().unwrap();
            assert_eq!(held, phase.admitted, "wave {wave}, tick {tick}");
        }
        if wave {
            zone.restart_owner();
            for _ in 0..3 {
                zone.step();
            }
            assert_eq!(zone.fixture.zone.unreleased().unwrap(), []);
        }
    }
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let id = ExitOperation::new([7; 16]).unwrap();
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.fixture.zone.command(Command::Abandon { id }).unwrap();
    zone.step();
    let phase = zone.fixture.zone.deployed().unwrap().clone();
    assert!(
        matches!(
            phase.decisions[..],
            [Decision::Admitted(_), Decision::Accepted]
        ),
        "{phase:?}"
    );
    assert_eq!(phase.admitted, []);
    zone.unread();
    assert_eq!(zone.fixture.zone.unreleased().unwrap(), []);
}

#[test]
fn a_shard_that_needs_a_host_gets_it_on_a_tick_with_an_actuation_and_on_no_survey_without_one() {
    use crate::failover::standbys::Need;
    let stored = |cell: &Actuated| {
        let now = cell.snapshot();
        (now.shards, now.census)
    };
    let needs = |survey: &Survey| match state_of(survey.plan(), 1).0 {
        ShardState::Enrolling { need, .. } => Some(need),
        _ => None,
    };
    for need in [Need::Standby, Need::Fresh] {
        let mut cell = Actuated::new(6, 1);
        if need == Need::Fresh {
            let owner = cell.shard(1).owner;
            cell.lose(owner.get());
        }
        let mut planned = cell.survey();
        for _ in 0..60 {
            if needs(&planned) == Some(need) && reserved(&planned).is_some() {
                break;
            }
            cell.now_us += 10 * S;
            planned = cell.survey();
        }
        let read = state_of(planned.plan(), 1);
        assert_eq!(needs(&planned), Some(need), "{read:?}");
        let before = stored(&cell);
        for tick in 0..30 {
            cell.now_us += 10 * S;
            planned = cell.survey();
            assert_eq!(needs(&planned), Some(need), "{need:?}, tick {tick}");
            assert!(reserved(&planned).is_some(), "{need:?}, tick {tick}");
            assert_eq!(stored(&cell), before, "{need:?}, tick {tick}");
        }
        cell.actuate(&planned);
        assert_ne!(stored(&cell), before, "{need:?}");
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Halt {
    Reopened,
    Presumed,
}

fn deployed_state(cell: &Actuated) -> (State, Option<Reason>) {
    let outcome = cell.zone.deployed().unwrap();
    (outcome.state, outcome.reason)
}

fn halted_past_the_progress_bound(cell: &mut Actuated) -> (State, Option<Reason>) {
    cell.zone.command(handoff_of(cell, 2)).unwrap();
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    for _ in 0..70 {
        turn_over(cell, None);
        if deployed_state(cell) == halted {
            break;
        }
    }
    assert_eq!(deployed_state(cell), halted);
    halted
}

fn successor_of(cell: &mut Actuated, predecessor: Predecessor) {
    cell.bounds = cell.bounds.clone().served();
    cell.restart();
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(2, 2, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let opened = (cell.zone).open_deploy(&gate, bounds, deadline(), 200, predecessor);
    assert_eq!(opened, Ok(()));
}

fn reserved_behind_a_halt(halt: Halt, fresh: bool) -> Option<crate::failover::standbys::Need> {
    let mut cell = shared_candidate();
    let halted = match halt {
        Halt::Reopened => halted_past_the_progress_bound(&mut cell),
        Halt::Presumed => (State::Halted, Some(Reason::Halted)),
    };
    let handed = cell.zone.handover();
    let record = cell.shard(2);
    cell.lose(record.standby.unwrap().get());
    if fresh {
        cell.lose(record.owner.get());
    }
    let sent = cell.fixture.world.requests.len();
    let handed = match halt {
        Halt::Reopened => {
            let gate = StandbyGate::qualified();
            let bounds = Bounds::new(2, 2, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
            let reopened =
                (cell.zone).open_deploy(&gate, bounds, deadline(), 200, Predecessor::Read);
            assert_eq!(reopened, Ok(()));
            None
        }
        Halt::Presumed => {
            successor_of(&mut cell, Predecessor::Unread);
            assert!(handed.is_some());
            handed
        }
    };
    let carried = cell.zone.gate().unwrap();
    assert_eq!((carried.halt(), carried.rebuilt()), (halted.1, false));
    let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), handed, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    let mut second = handoff_of(&cell, 1);
    if let Command::Handoff { id, .. } = &mut second {
        *id = ExitOperation::new([8; 16]).unwrap();
    }
    cell.zone.phased(second).unwrap();
    let reserves = |survey: &Survey| {
        let second = |step: &Step| matches!(step, Step::Reserve { shard, .. } if shard.get() == 2);
        survey.plan().steps.iter().any(second)
    };
    let mut decisions = Vec::new();
    let mut planned = turn_over(&mut cell, None);
    for _ in 0..120 {
        assert_eq!(deployed_state(&cell), halted);
        decisions.extend(cell.zone.deployed().unwrap().decisions.iter().copied());
        if reserves(&planned) {
            break;
        }
        planned = turn_over(&mut cell, None);
    }
    assert!(
        reserves(&planned),
        "fresh {fresh}: {:?}",
        state_of(planned.plan(), 2)
    );
    let next = surveyed_over(&mut cell, None);
    assert_eq!(gate_pair(&next), Some(halted));
    assert_eq!(decisions, [Decision::Refused(Reason::Halted)]);
    assert_eq!(cell.zone.unreleased().unwrap(), []);
    let ended = &cell.zone.deployed().unwrap().abandoned;
    assert_eq!(ended.len(), usize::from(matches!(halt, Halt::Reopened)));
    let cancels: Vec<ExitOperation> = (ended.iter())
        .map(|action| cancel_identity(action.id))
        .collect();
    let later = &operations_sent(&cell.fixture)[sent..];
    assert!(
        later.iter().all(|sent| cancels.contains(sent)),
        "each request behind the rebuild ends an action that the rebuild abandoned: {later:?}"
    );
    cell.zone.phased(resumption()).unwrap();
    acted(&mut cell, next);
    let resumed = cell.zone.deployed().unwrap();
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_ne!(resumed.state, State::Halted);
    assert_eq!(cell.zone.gate().unwrap().halt(), None);
    match state_of(planned.plan(), 2).0 {
        ShardState::Enrolling { need, .. } => Some(need),
        _ => None,
    }
}

#[test]
fn a_halted_gate_of_a_reopen_behind_its_rebuild_admits_and_sends_nothing_and_the_loop_reserves_a_standby()
 {
    use crate::failover::standbys::Need;
    let need = reserved_behind_a_halt(Halt::Reopened, false);
    assert_eq!(need, Some(Need::Standby));
}

#[test]
fn a_halted_gate_of_a_reopen_behind_its_rebuild_leaves_the_loop_to_reserve_a_fresh_host() {
    use crate::failover::standbys::Need;
    let need = reserved_behind_a_halt(Halt::Reopened, true);
    assert_eq!(need, Some(Need::Fresh));
}

#[test]
fn a_first_open_behind_an_unread_predecessor_halts_the_gate_over_a_record_with_no_halt_and_the_loop_reserves_a_standby()
 {
    use crate::failover::standbys::Need;
    let need = reserved_behind_a_halt(Halt::Presumed, false);
    assert_eq!(need, Some(Need::Standby));
}

#[test]
fn a_first_open_behind_an_unread_predecessor_halts_the_gate_and_leaves_the_loop_to_reserve_a_fresh_host()
 {
    use crate::failover::standbys::Need;
    let need = reserved_behind_a_halt(Halt::Presumed, true);
    assert_eq!(need, Some(Need::Fresh));
}

#[test]
fn a_loop_ended_in_order_hands_its_successor_the_gate_s_last_state_with_its_halt_or_with_none() {
    for halted in [false, true] {
        let mut cell = shared_candidate();
        let last = match halted {
            true => halted_past_the_progress_bound(&mut cell),
            false => deployed_state(&cell),
        };
        let log = cell.zone.unreleased().unwrap();
        let handed = cell.zone.handover();
        assert_eq!((log.len(), handed.is_some()), (usize::from(halted), true));
        let sent = cell.fixture.world.requests.len();
        successor_of(&mut cell, Predecessor::Read);
        let rebuilt = (cell.zone).rebuild_deploy(log, Vec::new(), handed, cell.now_us);
        assert_eq!(rebuilt, Some(Ok(())));
        let taken = cell.zone.gate().unwrap();
        assert_eq!(taken.halt(), last.1.filter(|_| halted), "halted {halted}");
        if halted {
            turn_over(&mut cell, None);
            assert_eq!(deployed_state(&cell), last);
            assert_eq!(cell.fixture.world.requests.len(), sent);
            continue;
        }
        let idle = (State::Idle, Some(Reason::NoWave));
        for _ in 0..60 {
            turn_over(&mut cell, None);
            assert_ne!(deployed_state(&cell).0, State::Halted);
            if deployed_state(&cell) == idle {
                break;
            }
        }
        assert_eq!(deployed_state(&cell), idle);
        cell.zone.command(handoff_of(&cell, 2)).unwrap();
        turn_over(&mut cell, None);
        let decided = cell.zone.deployed().unwrap().decisions.clone();
        assert!(
            matches!(decided[..], [Decision::Admitted(_)]),
            "{decided:?}"
        );
        for _ in 0..3 {
            turn_over(&mut cell, None);
        }
        assert!(cell.fixture.world.requests.len() > sent);
    }
}

#[test]
fn the_loop_hands_its_caller_an_action_under_its_logged_time_behind_a_rebuild_that_took_it_by_the_record()
 {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let admitted = zone.fixture.zone.deployed().unwrap().admitted.clone();
    assert_eq!(admitted.len(), 1);
    let handed = zone.fixture.zone.handover();
    zone.step();
    zone.open(101);
    let rebuilt = (zone.fixture.zone).rebuild_deploy(Vec::new(), Vec::new(), handed, zone.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    assert!(zone.now_us > admitted[0].admitted_us);
    let read = zone.fixture.zone.unreleased().unwrap();
    assert_eq!(read, admitted);
    let replayed = (zone.fixture.zone).rebuild_deploy(read, Vec::new(), None, zone.now_us);
    assert_eq!(replayed, Some(Ok(())));
}

#[test]
fn a_presumed_halt_withholds_a_restored_handoff_s_request_until_a_resume() {
    let mut cell = shared_candidate();
    cell.zone.command(handoff_of(&cell, 2)).unwrap();
    turn_over(&mut cell, None);
    let log = cell.zone.unreleased().unwrap();
    let handed = cell.zone.handover();
    assert_eq!((log.len(), handed.is_some()), (1, true));
    let sent = cell.fixture.world.requests.len();
    successor_of(&mut cell, Predecessor::Unread);
    let rebuilt = (cell.zone).rebuild_deploy(log.clone(), Vec::new(), handed, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    let halted = (State::Halted, Some(Reason::Halted));
    for tick in 0..30 {
        turn_over(&mut cell, None);
        assert_eq!(deployed_state(&cell), halted, "tick {tick}");
        assert_eq!(cell.zone.unreleased().unwrap(), log, "tick {tick}");
        assert_eq!(cell.fixture.world.requests.len(), sent, "tick {tick}");
    }
    cell.zone.phased(resumption()).unwrap();
    for _ in 0..3 {
        turn_over(&mut cell, None);
        assert_ne!(deployed_state(&cell).0, State::Halted);
    }
    let (to, bytes) = cell.fixture.world.requests.last().unwrap();
    let key = RequestKey::derive(&host_key(to.get()));
    let request = *decode(bytes, *to, &key).unwrap().request();
    assert!(cell.fixture.world.requests.len() > sent);
    assert_eq!(request.operation, log[0].id);
}

#[test]
fn a_resume_queued_ahead_of_the_first_rebuild_is_refused_by_the_first_phase_behind_it() {
    let mut cell = shared_candidate();
    cell.zone.command(handoff_of(&cell, 2)).unwrap();
    turn_over(&mut cell, None);
    let log = cell.zone.unreleased().unwrap();
    let handed = cell.zone.handover();
    let sent = cell.fixture.world.requests.len();
    successor_of(&mut cell, Predecessor::Unread);
    cell.zone.phased(resumption()).unwrap();
    let rebuilt = (cell.zone).rebuild_deploy(log.clone(), Vec::new(), handed, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    turn_over(&mut cell, None);
    let first = cell.zone.deployed().unwrap();
    assert_eq!(first.decisions, [Decision::Refused(Reason::Rebuilding)]);
    assert_eq!(deployed_state(&cell), (State::Halted, Some(Reason::Halted)));
    assert_eq!(cell.zone.unreleased().unwrap(), log);
    assert_eq!(cell.fixture.world.requests.len(), sent);
    cell.zone.phased(resumption()).unwrap();
    turn_over(&mut cell, None);
    assert_eq!(
        cell.zone.deployed().unwrap().decisions,
        [Decision::Accepted]
    );
    assert_ne!(deployed_state(&cell).0, State::Halted);
}

#[test]
fn a_resume_of_a_presumed_halt_under_the_operator_s_hold_sends_no_copy_until_the_hold_clears() {
    let mut cell = shared_candidate();
    cell.zone.command(handoff_of(&cell, 2)).unwrap();
    turn_over(&mut cell, None);
    let log = cell.zone.unreleased().unwrap();
    let handed = cell.zone.handover();
    let sent = cell.fixture.world.requests.len();
    successor_of(&mut cell, Predecessor::Unread);
    let rebuilt = (cell.zone).rebuild_deploy(log.clone(), Vec::new(), handed, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    let hold = |cell: &mut Actuated, held: bool| {
        let listing = cell.fixture.listing.as_mut().unwrap();
        listing.version += 1;
        listing.zone_hold = held;
    };
    hold(&mut cell, true);
    let read = |cell: &mut Actuated| {
        turn_over(cell, None);
        let copies = cell.fixture.world.requests.len() - sent;
        (deployed_state(cell), copies)
    };
    let halted = (State::Halted, Some(Reason::Halted));
    for tick in 0..3 {
        assert_eq!(read(&mut cell), (halted, 0), "tick {tick}");
    }
    cell.zone.phased(resumption()).unwrap();
    let held = (State::Held, Some(Reason::OperatorHold));
    for tick in 0..5 {
        assert_eq!(read(&mut cell), (held, 0), "tick {tick}");
    }
    hold(&mut cell, false);
    let (state, copies) = read(&mut cell);
    assert_eq!((state.0, copies), (State::Verifying, 1));
    let (to, bytes) = cell.fixture.world.requests.last().unwrap();
    let key = RequestKey::derive(&host_key(to.get()));
    let request = *decode(bytes, *to, &key).unwrap().request();
    assert_eq!(request.operation, log[0].id);
}

#[test]
fn a_reopen_reads_the_halt_of_the_open_phase_s_gate_whatever_its_caller_names_the_predecessor() {
    let mut cell = shared_candidate();
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(2, 2, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    assert_eq!(cell.zone.gate().unwrap().halt(), None);
    let reopened = (cell.zone).open_deploy(&gate, bounds, deadline(), 200, Predecessor::Unread);
    assert_eq!(reopened, Ok(()));
    assert_eq!(cell.zone.gate().unwrap().halt(), None);
    let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    let halted = halted_past_the_progress_bound(&mut cell);
    let again = (cell.zone).open_deploy(&gate, bounds, deadline(), 300, Predecessor::Unread);
    assert_eq!(again, Ok(()));
    assert_eq!(cell.zone.gate().unwrap().halt(), halted.1);
}

#[test]
fn a_presumed_gate_that_never_rebuilt_hands_on_no_record_and_its_successor_opens_unread_again() {
    let mut cell = shared_candidate();
    let older = cell.zone.handover();
    assert!(older.is_some());
    successor_of(&mut cell, Predecessor::Unread);
    turn_over(&mut cell, None);
    let waiting = (State::Held, Some(Reason::Rebuilding));
    assert_eq!(deployed_state(&cell), waiting);
    let unseeded = cell.zone.gate().unwrap();
    assert_eq!(unseeded.halt(), Some(Reason::Halted));
    assert_eq!(
        (cell.zone.handover().is_some(), cell.zone.rebuilt()),
        (false, Some(false)),
        "the presumed gate hands on no record ahead of its first rebuild, and the rebuild wait tells its \
         open phase from a closed one"
    );
    for (predecessor, halt) in [
        (Predecessor::Read, None),
        (Predecessor::Unread, Some(Reason::Halted)),
    ] {
        successor_of(&mut cell, predecessor);
        let rebuilt =
            (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), older.clone(), cell.now_us);
        assert_eq!(rebuilt, Some(Ok(())));
        assert_eq!(cell.zone.gate().unwrap().halt(), halt, "{predecessor:?}");
    }
}

fn resume_at(started_s: u32, counter: u32) -> Command {
    let order = crate::failover::rollout::Order::of(started_s, counter);
    Command::Resume { order }
}

fn resume_decided(cell: &mut Actuated, started_s: u32, counter: u32) -> Vec<Decision> {
    cell.zone.command(resume_at(started_s, counter)).unwrap();
    turn_over(cell, None);
    cell.zone.deployed().unwrap().decisions.clone()
}

#[test]
fn an_open_that_names_its_predecessor_unread_refuses_each_command_at_or_below_its_started_s() {
    let overtaken = [Decision::Refused(Reason::Overtaken)];
    let halted = (State::Halted, Some(Reason::Halted));
    let mut cell = shared_candidate();
    let handed = cell.zone.handover();
    successor_of(&mut cell, Predecessor::Unread);
    let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), handed, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    turn_over(&mut cell, None);
    assert_eq!(deployed_state(&cell), halted);
    for (started_s, counter) in [(199, u32::MAX), (200, 0)] {
        let old = resume_decided(&mut cell, started_s, counter);
        assert_eq!(old, overtaken, "{started_s} {counter}");
        assert_eq!(deployed_state(&cell), halted, "{started_s} {counter}");
    }
    assert_eq!(resume_decided(&mut cell, 200, 1), [Decision::Accepted]);
    assert_ne!(deployed_state(&cell).0, State::Halted);
}

#[test]
fn a_reopen_and_an_open_that_names_its_predecessor_read_take_the_highest_order_and_set_no_floor() {
    let overtaken = [Decision::Refused(Reason::Overtaken)];
    let accepted = [Decision::Accepted];
    let mut cell = shared_candidate();
    assert_eq!(resume_decided(&mut cell, 100, 1), accepted);
    assert_eq!(resume_decided(&mut cell, 100, 2), accepted);
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(2, 2, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let reopened = (cell.zone).open_deploy(&gate, bounds, deadline(), 200, Predecessor::Unread);
    assert_eq!(reopened, Ok(()));
    let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    assert_eq!(resume_decided(&mut cell, 100, 1), overtaken);
    assert_eq!(resume_decided(&mut cell, 100, 2), accepted);
    assert_eq!(resume_decided(&mut cell, 100, 3), accepted);
    let handed = cell.zone.handover();
    successor_of(&mut cell, Predecessor::Read);
    let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), handed, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    assert_eq!(resume_decided(&mut cell, 100, 2), overtaken);
    assert_eq!(resume_decided(&mut cell, 100, 3), accepted);
    assert_eq!(resume_decided(&mut cell, 100, 4), accepted);
}

#[test]
fn a_command_whose_order_names_a_started_s_above_the_open_phase_s_is_refused_ahead_of_the_queue() {
    use crate::failover::rollout::Order;
    let accepted = [Decision::Accepted];
    let mut cell = shared_candidate();
    assert_eq!(resume_decided(&mut cell, 100, 1), accepted);
    let sent = |order: Order| {
        [
            Command::Resume { order },
            at(order, start_of(Color(1))),
            at(order, rollback_of(Color(1))),
        ]
    };
    for started_s in [101, u32::MAX] {
        for command in sent(Order::of(started_s, u32::MAX)) {
            let refused = CommandRefusal::Ahead {
                order_started_s: started_s,
                phase_started_s: 100,
            };
            assert_eq!(cell.zone.command(command), Err(refused), "{started_s}");
        }
    }
    turn_over(&mut cell, None);
    assert_eq!(cell.zone.deployed().unwrap().decisions, []);
    assert_eq!(resume_decided(&mut cell, 100, 2), accepted);
    assert_eq!(
        resume_decided(&mut cell, 99, u32::MAX),
        [Decision::Refused(Reason::Overtaken)]
    );
    assert_eq!(resume_decided(&mut cell, 100, 3), accepted);
}

#[test]
fn a_first_rebuild_that_takes_no_record_holds_the_number_of_the_loop_s_first_open_as_its_floor() {
    let overtaken = [Decision::Refused(Reason::Overtaken)];
    let accepted = [Decision::Accepted];
    let mut cell = shared_candidate();
    successor_of(&mut cell, Predecessor::Read);
    let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    turn_over(&mut cell, None);
    assert_eq!(cell.zone.gate().unwrap().halt(), None);
    for (started_s, counter) in [(199, u32::MAX), (200, 0)] {
        let old = resume_decided(&mut cell, started_s, counter);
        assert_eq!(old, overtaken, "{started_s} {counter}");
    }
    assert_eq!(resume_decided(&mut cell, 200, 1), accepted);

    let mut cell = shared_candidate();
    successor_of(&mut cell, Predecessor::Read);
    cell.zone.command(resume_at(200, 1)).unwrap();
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(2, 2, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let reopened = (cell.zone).open_deploy(&gate, bounds, deadline(), 300, Predecessor::Read);
    assert_eq!(reopened, Ok(()));
    let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    turn_over(&mut cell, None);
    assert_eq!(
        cell.zone.deployed().unwrap().decisions,
        accepted,
        "the command queued ahead of the reopen stands above the first open's number"
    );
    assert_eq!(resume_decided(&mut cell, 199, u32::MAX), overtaken);
    assert_eq!(resume_decided(&mut cell, 300, 1), accepted);
}

fn rewritten(zone: &Zone, edit: impl FnOnce(ShardRecord) -> ShardRecord) {
    use crate::failover::records::Record;
    use crate::storage::store::{Outcome, Write};
    let key = Key::Shard(record_shard());
    let item = zone.fixture.store.0.borrow().current(&key).cloned();
    let item = item.expect("the shard record");
    let value = edit(ShardRecord::decode(&item.value).unwrap()).encode();
    let write = Write::Exact {
        expect: item.version,
        value,
    };
    let mut raw = zone.fixture.store.clone();
    let outcome = Store::write(&mut raw, &key, &write);
    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
}

fn slots_of(zone: &Zone) -> (u32, u32) {
    let mut client = Client::open(zone.fixture.store.clone(), MemLog::default()).unwrap();
    let read = client.read::<VolumeRecord>(Key::Volume(zone.record().active));
    let layout = read.unwrap().value().layout;
    (layout.slots, layout.slot_units)
}

fn naming(record: ShardRecord, slot: u32, units: u32) -> ShardRecord {
    use crate::failover::records::NamedCheckpoint;
    let generation = u32::try_from(record.generation.get()).unwrap();
    let session = crate::net::ownership::session_of(generation, record.attempts * 2);
    let capture = record.checkpoint.map_or(1, |named| named.capture + 1);
    ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot,
            session,
            capture,
            units,
        }),
        ..record
    }
}

#[test]
fn a_handoff_is_refused_no_standby_until_a_host_can_complete_on_the_shard_record() {
    use crate::failover::restart::tests::{at_the_empty_page, below_the_empty_page};
    type Edit = fn(ShardRecord, (u32, u32)) -> ShardRecord;
    let sound: [(&str, Edit); 3] = [
        ("the record as the fixture wrote it", |record, _| record),
        (
            "a checkpoint in the last slot at a slot's unit count",
            |record, (slots, units)| naming(record, slots - 1, units),
        ),
        ("a page cap at the empty coverage page", |record, _| {
            ShardRecord {
                page_cap: at_the_empty_page(),
                ..record
            }
        }),
    ];
    for (name, edit) in sound {
        let mut zone = Zone::new();
        zone.open(100);
        zone.rebuild(Vec::new());
        let layout = slots_of(&zone);
        rewritten(&zone, |record| edit(record, layout));
        zone.fixture.zone.command(zone.handoff(7)).unwrap();
        zone.step();
        let decisions = zone.fixture.zone.deployed().unwrap().decisions.clone();
        assert!(
            matches!(decisions[..], [Decision::Admitted(_)]),
            "{name}: {decisions:?}"
        );
    }
    let refused: [(&str, Edit, Edit); 3] = [
        (
            "a checkpoint at the layout's slot count",
            |record, (slots, _)| naming(record, slots, 1),
            |record, (slots, _)| naming(record, slots - 1, 1),
        ),
        (
            "a checkpoint one unit past a slot's unit count",
            |record, (_, units)| naming(record, 0, units + 1),
            |record, (_, units)| naming(record, 0, units),
        ),
        (
            "a page cap one byte below the empty coverage page",
            |record, _| ShardRecord {
                page_cap: below_the_empty_page(),
                ..record
            },
            |record, _| ShardRecord {
                page_cap: at_the_empty_page(),
                ..record
            },
        ),
    ];
    for (name, edit, repair) in refused {
        let mut zone = Zone::new();
        zone.open(100);
        zone.rebuild(Vec::new());
        let layout = slots_of(&zone);
        rewritten(&zone, |record| edit(record, layout));
        zone.fixture.zone.command(zone.handoff(7)).unwrap();
        zone.step();
        let decisions = zone.fixture.zone.deployed().unwrap().decisions.clone();
        assert_eq!(decisions, [Decision::Refused(Reason::NoStandby)], "{name}");
        zone.step();
        assert_eq!((zone.unreleased(), zone.requests().len()), (0, 0), "{name}");
        rewritten(&zone, |record| repair(record, layout));
        zone.fixture.zone.command(zone.handoff(8)).unwrap();
        zone.step();
        let decisions = zone.fixture.zone.deployed().unwrap().decisions.clone();
        assert!(
            matches!(decisions[..], [Decision::Admitted(_)]),
            "{name}, rewritten: {decisions:?}"
        );
    }
}

#[test]
fn an_admitted_transfer_s_copy_waits_while_no_host_can_complete_on_the_shard_record() {
    let mut zone = Zone::new();
    zone.open(100);
    zone.rebuild(Vec::new());
    let (slots, _) = slots_of(&zone);
    zone.fixture.zone.command(zone.handoff(7)).unwrap();
    zone.step();
    let decisions = zone.fixture.zone.deployed().unwrap().decisions.clone();
    assert!(
        matches!(decisions[..], [Decision::Admitted(_)]),
        "{decisions:?}"
    );
    rewritten(&zone, |record| naming(record, slots, 1));
    for _ in 0..3 {
        let survey = zone.step();
        let read = gate_pair(&survey);
        assert_ne!(
            read.map(|(state, _)| state),
            Some(State::Halted),
            "{read:?}"
        );
        assert_eq!((zone.unreleased(), zone.requests().len()), (1, 0));
    }
    rewritten(&zone, |record| naming(record, slots - 1, 1));
    zone.step();
    assert_eq!((zone.unreleased(), zone.requests().len()), (1, 1));
}

#[test]
fn a_gate_of_a_narrow_writer_admits_a_restart_over_a_record_past_its_own_last_lsn() {
    use super::wide_record::{NARROW_END, chain_ending_at};
    use crate::failover::restart::{self, Check};
    use crate::failover::rollout::{Authorization, Release, Wave};
    let _narrow = crate::storage::store_tests::narrow_writer();
    let writing = |writes: (u32, u32)| {
        let current = FormatSet::current();
        let mut rows = Family::ALL.map(|family| current.versions(family));
        rows[Family::ShardRecord.position()] = Versions {
            reads: (2, 7),
            writes,
        };
        FormatSet::new(rows).unwrap()
    };
    let held = (State::Held, Some(Reason::Incompatible), 0);
    let admitted = (State::Admitting, None, 1);
    for (standby_build, answer) in [(OLD, held), (NEW, admitted)] {
        let mut cell = Actuated::new(6, 1);
        cell.run_until(240, Actuated::designated);
        chain_ending_at(&cell, NARROW_END + 1);
        let record = cell.shard(1);
        let layout = cell.volume(1).layout;
        assert!(matches!(
            restart::completable(&record, &layout),
            Err(Check::PastLimit(_))
        ));
        assert_eq!(restart::record_fits(&record, &layout), Ok(()));
        let standby = record.standby.expect("a designated standby").get();
        for number in 1..=cell.fixture.hosts {
            cell.fixture.digests.insert(number, OLD);
        }
        cell.fixture.digests.insert(standby, standby_build);
        let gate = StandbyGate::qualified();
        let opened = cell.zone.open_served(&gate, gate_bounds(), deadline(), 100);
        assert_eq!(opened, Ok(()));
        assert_eq!(
            cell.zone
                .rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us),
            Some(Ok(()))
        );
        let color = (cell.fixture.directory().hosts().iter())
            .find(|entry| entry.host == record.owner)
            .unwrap()
            .placement
            .color;
        let start = Command::Start {
            order: mint(),
            authorization: Authorization {
                wave: Wave { zone: ZONE, color },
                target: NEW,
                until_us: u64::MAX,
            },
            release: Release {
                id: 1,
                target: NEW,
                configuration: [0x22; 32],
                policy: 1,
                colors: vec![color],
                formats: vec![(OLD, writing((2, 4))), (NEW, writing((2, 7)))],
            },
        };
        cell.zone.phased(start).unwrap();
        let waits = |number: u64| match number == standby {
            true => vec![VolumeEntry {
                shard: record.shard,
                named: Some(true),
                phase: Some(Phase::Standby),
                ..bare(record.active.as_str(), RecordedRole::Standby)
            }],
            false => Vec::new(),
        };
        let survey = cell.survey_of(waits);
        cell.actuate(&survey);
        let outcome = cell.zone.deployed().unwrap();
        assert_eq!(outcome.decisions, [Decision::Accepted]);
        let read = (outcome.state, outcome.reason, outcome.admitted.len());
        assert_eq!(read, answer, "the standby's build writes {standby_build:?}");
    }
}

#[path = "deploy_pair.rs"]
mod pair;
