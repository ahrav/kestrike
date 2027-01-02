//! The zone loop over a shard whose record states `Instance` or `Attached` reach, with the owner's host lost and
//! the active volume unlisted or in `error`: over a run longer than the configured loss run, with every shard read,
//! the loop plans no step for the shard and writes none of its records, while the same fixture at `Shared` reach
//! plans the replacement and writes its receipt.

use std::collections::BTreeMap;

use crate::failover::attachments::InstanceId;
use crate::failover::loss::tests::{Plant, with_plant};
use crate::failover::loss::{
    Decision, Evidence, Health, JudgedTenure, Phase, Receipt, single_reach,
};
use crate::failover::records::{
    Execution, Label, LabelState, Reach, Record, ShardRecord, TenureBinding, VolumeRecord,
    VolumeState,
};
use crate::failover::report::status::{BLOCKERS, CLASSES, Class, STANDBYS, Standby};
use crate::failover::report::{Ended, Metadata, Phase as OwnerPhase, VolumeEntry};
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::standbys::{Attach, Census, Entry, Need, Population};
use crate::failover::zone_loop::Tick;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::{
    HostEvidence, Instance, InstanceState, ListedVolumeState, StatusCheck, VolumeCondition,
    VolumeJudgement, VolumeStatus, loss_run,
};
use crate::failover::zone_loop::observe::{HostView, ShardRecords};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::replace::Replaced;
use crate::failover::zone_loop::status::{Blocker, EnrollPhase, ShardState};
use crate::host::duties::tests::rewrite;
use crate::net::ownership::ShardGeneration;
use crate::storage::store::Key;
use crate::storage::store::sim::Arm;

use super::actuate::{Cell, census_of, hosts_of, owner};
use super::config::config_of;
use super::directory::instance;
use super::observe::{S, ZONE, condition, entry, error, id, in_use, owner_of, verdict, volume};
use super::wide_record::{NARROW_END, chain_ending_at};
use super::world::Event;

const HOSTS: u64 = 6;
const TICKS: usize = 40;
const NAMED: (ShardState, Option<Blocker>) =
    (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed));

fn with_reach(cell: &Cell, reach: Reach) {
    rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
        reach,
        ..record
    });
}

fn commits(cell: &Cell) -> BTreeMap<Key, usize> {
    let held = cell.store().0.borrow();
    held.keys()
        .map(|key| (*key, held.commit_count(key)))
        .collect()
}

fn written(cell: &Cell, before: &BTreeMap<Key, usize>) -> Vec<Key> {
    let after = commits(cell);
    let moved =
        (after.iter()).filter(|(key, count)| before.get(*key).copied().unwrap_or(0) != **count);
    moved.map(|(key, _)| *key).collect()
}

fn assert_no_plan(survey: &Survey, context: &str) {
    let row = survey.plan().shards.iter().find(|plan| plan.shard == id(1));
    let state = row.map(|row| row.state);
    assert!(
        state.is_some_and(|state| !matches!(state, ShardState::Unobserved(_))),
        "the planner assessed shard 1: {context}: {state:?}"
    );
    let found = planned(survey);
    assert!(
        found.is_empty(),
        "a single-reach shard plans no step: {context}: {found:?}"
    );
}

fn assert_no_writes(cell: &Cell, before: &BTreeMap<Key, usize>, context: &str) {
    let moved = written(cell, before);
    assert!(
        moved.is_empty(),
        "a single-reach shard writes no record: {context}: {moved:?}"
    );
}

fn planned(survey: &Survey) -> Vec<String> {
    let mut found: Vec<String> = (survey.plan().steps.iter())
        .filter(|step| step.shard() == id(1))
        .map(|step| format!("{step:?}"))
        .collect();
    let row = survey.plan().shards.iter().find(|plan| plan.shard == id(1));
    let state = row.map(|row| row.state);
    if matches!(
        state,
        Some(ShardState::Replacing { .. } | ShardState::Enrolling { .. })
    ) {
        found.push(format!("{state:?}"));
    }
    found
}

pub(super) fn judgement(survey: &Survey) -> VolumeJudgement {
    records(survey, 1).judgement
}

fn records(survey: &Survey, number: u32) -> &ShardRecords {
    let zone = survey.observation().zone.as_ref().unwrap();
    let view = zone.shards.iter().find(|view| view.shard == id(number));
    view.unwrap().records.as_ref().unwrap().as_ref().unwrap()
}

pub(super) fn attached_pair(loss_ticks: u32) -> Cell {
    let mut config = config_of(8);
    config.loss_ticks = loss_ticks;
    let mut cell = Cell::with(HOSTS, 2, true, config.validate().unwrap());
    for shard in [1, 2] {
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(shard)), |record| ShardRecord {
            reach: Reach::Attached,
            binding: Some(TenureBinding {
                instance: instance(owner_of(shard, HOSTS).get()),
                execution: Execution::new(*b"incarn-7"),
            }),
            ..record
        });
    }
    cell.fixture.world.volume(volume(1), error());
    cell
}

const SETTLED: u64 = 300 * S;

fn owner_host() -> u64 {
    owner_of(1, HOSTS).get()
}

fn labeled(state: LabelState) -> Option<Label> {
    let id = crate::storage::FormatId([0x5a; 16]);
    Some(Label { state, id })
}

fn single_cell(reach: Reach, label: Option<Label>) -> Cell {
    let mut config = config_of(8);
    config.loss_ticks = 3;
    let cell = Cell::with(HOSTS, 2, true, config.validate().unwrap());
    assert_eq!(cell.bounds.config().stopped_dwell_us, SETTLED);
    edit(&cell, |record| ShardRecord {
        reach,
        label,
        binding: Some(TenureBinding {
            instance: instance(owner_host()),
            execution: Execution::new(*b"incarn-7"),
        }),
        ..record
    });
    cell
}

fn edit(cell: &Cell, change: impl FnOnce(ShardRecord) -> ShardRecord) {
    rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), change);
}

fn parked(cell: &Cell, metadata: Metadata) -> VolumeEntry {
    let record = cell.shard(1);
    let attempts = record.attempts;
    VolumeEntry {
        metadata: Some(metadata),
        phase: Some(OwnerPhase::Parked),
        ended: Some(Ended::Refused),
        ..entry(record.active.as_str(), 1, record.generation.get(), attempts)
    }
}

fn surveyed(cell: &mut Cell, own: Option<VolumeEntry>) -> Survey {
    let survey = cell.survey_of(|number| {
        let own = own.filter(|_| number == owner_host());
        own.into_iter().collect()
    });
    let zone = survey.observation().zone.as_ref().expect("a read zone");
    let unread = cell.faults.borrow().unread == Some(Key::Shard(id(1)));
    let view = zone.shards.iter().find(|view| view.shard == id(1)).unwrap();
    assert_eq!(
        view.records.is_err(),
        unread,
        "premise: the shard's records"
    );
    survey
}

fn owner_verdict(survey: &Survey) -> HostEvidence {
    let zone = survey.observation().zone.as_ref().expect("a read zone");
    let owner = |view: &&HostView| view.entry.host == host(owner_host());
    zone.hosts.iter().find(owner).unwrap().verdict
}

fn read(cell: &mut Cell, own: Option<VolumeEntry>) -> Option<Evidence> {
    let survey = surveyed(cell, own);
    cell.zone.evidence(&survey, id(1))
}

fn next(cell: &mut Cell, own: Option<VolumeEntry>) -> Option<Evidence> {
    let evidence = read(cell, own);
    cell.now_us += 10 * S;
    evidence
}

fn none_over(cell: &mut Cell, own: Option<VolumeEntry>, ticks: usize, row: &str) {
    for tick in 0..ticks {
        assert!(next(cell, own).is_none(), "{row}: tick {tick}");
    }
}

fn lost(cell: &Cell, evidence: Option<Evidence>, row: &str) -> Decision {
    let evidence = evidence.unwrap_or_else(|| panic!("{row}: no evidence"));
    let record = cell.shard(1);
    let committed = record
        .label
        .is_some_and(|label| label.state == LabelState::Committed);
    assert_eq!(
        evidence.mark(),
        JudgedTenure {
            owner: record.owner,
            attempts: record.attempts,
            committed,
        },
        "{row}: the mark names the record's own tenure"
    );
    single_reach(&record, &evidence)
}

fn provisions(cell: &Cell, evidence: Option<Evidence>, row: &str) {
    let decision = lost(cell, evidence, row);
    let next = cell.shard(1).generation.get() + 1;
    assert!(
        matches!(decision, Decision::Provision(request) if request.generation.get() == next),
        "{row}: {decision:?}"
    );
}

fn listed(cell: &mut Cell, number: u64, state: InstanceState) {
    let mut rows = cell.fixture.world.instances.iter_mut();
    let row = rows.find(|row| row.instance == instance(number)).unwrap();
    row.state = state;
}

#[test]
fn a_parked_entry_under_a_committed_label_is_evidence_from_the_300th_second_of_its_tenure_and_not_before()
 {
    for reach in [Reach::Instance, Reach::Attached] {
        for metadata in [Metadata::OtherDevice, Metadata::BlankDevice] {
            let row = format!("{reach:?} {metadata:?}");
            let mut cell = single_cell(reach, labeled(LabelState::Committed));
            let own = Some(parked(&cell, metadata));
            let seen = cell.now_us;
            none_over(&mut cell, own, 15, &row);
            cell.faults.borrow_mut().unread = Some(Key::Shard(id(1)));
            assert!(next(&mut cell, own).is_none(), "{row}: an unread record");
            cell.faults.borrow_mut().unread = None;
            none_over(&mut cell, own, 13, &row);
            cell.now_us = seen + SETTLED - S;
            assert!(read(&mut cell, own).is_none(), "{row}: 299 s");
            cell.now_us = seen + SETTLED;
            let evidence = next(&mut cell, own);
            provisions(&cell, evidence, &row);

            cell.restart();
            let seen = cell.now_us;
            none_over(&mut cell, own, 30, &format!("{row}: a new loop"));
            assert_eq!(cell.now_us, seen + SETTLED);
            let evidence = next(&mut cell, own);
            provisions(&cell, evidence, &format!("{row}: a new loop at 300 s"));

            edit(&cell, |record| ShardRecord {
                attempts: record.attempts + 1,
                ..record
            });
            none_over(&mut cell, own, 40, &format!("{row}: the attempt ahead"));
            let own = Some(parked(&cell, metadata));
            none_over(&mut cell, own, 30, &format!("{row}: the raised attempt"));
            let evidence = next(&mut cell, own);
            let row = format!("{row}: the raised attempt at 300 s");
            provisions(&cell, evidence, &row);
            cell.clean();
        }
    }
}

#[test]
fn the_dwell_counts_from_the_first_survey_that_read_the_parked_entry_and_starts_again_behind_another()
 {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = single_cell(reach, labeled(LabelState::Committed));
        let own = parked(&cell, Metadata::BlankDevice);
        let starts = VolumeEntry {
            metadata: None,
            phase: Some(OwnerPhase::Starting),
            ended: None,
            ..own
        };
        let row = |what: &str| format!("{reach:?}: {what}");
        none_over(&mut cell, Some(starts), 40, &row("a starting owner"));
        none_over(&mut cell, Some(own), 20, &row("parked"));
        none_over(&mut cell, Some(starts), 1, &row("started again"));
        none_over(&mut cell, Some(own), 10, &row("parked again"));
        cell.silent.push(owner_host());
        none_over(&mut cell, None, 2, &row("two ticks with no new report"));
        cell.silent.clear();
        none_over(&mut cell, Some(own), 18, &row("reported again"));
        let evidence = next(&mut cell, Some(own));
        provisions(&cell, evidence, &row("300 s of the second park"));
        cell.clean();
    }
}

#[test]
fn a_parked_entry_with_no_committed_label_is_evidence_on_the_first_survey_that_reads_its_host_live()
{
    for reach in [Reach::Instance, Reach::Attached] {
        for label in [None, labeled(LabelState::Pending)] {
            let row = format!("{reach:?} {label:?}");
            let mut cell = single_cell(reach, label);
            let own = Some(parked(&cell, Metadata::OtherDevice));
            let first = surveyed(&mut cell, own);
            assert_eq!(owner_verdict(&first), HostEvidence::Unknown, "{row}");
            assert!(cell.zone.evidence(&first, id(1)).is_none(), "{row}");
            cell.now_us += 10 * S;
            let live = surveyed(&mut cell, own);
            assert_eq!(owner_verdict(&live), HostEvidence::Live, "{row}");
            let evidence = cell.zone.evidence(&live, id(1));
            provisions(&cell, evidence, &row);
            cell.clean();
        }
    }
}

#[test]
fn a_raised_attempt_starts_the_dwell_again_and_a_cut_off_host_or_a_damaged_root_never_ends_it() {
    let mut cell = single_cell(Reach::Instance, labeled(LabelState::Committed));
    let own = Some(parked(&cell, Metadata::BlankDevice));
    none_over(&mut cell, own, 29, "the first attempt");
    edit(&cell, |record| ShardRecord {
        attempts: record.attempts + 1,
        ..record
    });
    let own = Some(parked(&cell, Metadata::BlankDevice));
    none_over(&mut cell, own, 30, "the raised attempt");
    let evidence = next(&mut cell, own);
    provisions(&cell, evidence, "the raised attempt at 300 s");

    cell.silent.push(owner_host());
    let fresh = usize::try_from(cell.bounds.fresh_us() / (10 * S)).unwrap();
    for _ in 0..=fresh {
        let _ = next(&mut cell, own);
    }
    none_over(&mut cell, own, 2 * TICKS, "a host that was cut off since");

    let mut cell = single_cell(Reach::Instance, labeled(LabelState::Committed));
    let own = Some(parked(&cell, Metadata::SlotUnreadable));
    none_over(&mut cell, own, 2 * TICKS, "a damaged or an unread root");
    cell.clean();
}

#[test]
fn only_a_terminated_row_of_the_bound_instance_on_a_whole_and_timely_listing_is_evidence() {
    let mut cell = single_cell(Reach::Instance, labeled(LabelState::Committed));
    let bound = owner_host();
    cell.silent.push(bound);
    for state in [
        InstanceState::Stopping,
        InstanceState::Stopped,
        InstanceState::ShuttingDown,
    ] {
        listed(&mut cell, bound, state);
        none_over(&mut cell, None, TICKS, &format!("{state:?}"));
    }
    listed(&mut cell, bound, InstanceState::Running);
    let mut rows = cell.fixture.world.instances.iter_mut();
    let row = rows.find(|row| row.instance == instance(bound)).unwrap();
    (row.system_check, row.instance_check) = (StatusCheck::Impaired, StatusCheck::Impaired);
    none_over(&mut cell, None, TICKS, "impaired checks");
    let whole = std::mem::take(&mut cell.fixture.world.instances);
    none_over(&mut cell, None, TICKS, "a provider that lists nothing");
    cell.fixture.world.instances = whole;
    let mut retired = single_cell(Reach::Instance, labeled(LabelState::Committed));
    retired.list(host(bound), DirectoryState::Retired);
    none_over(&mut retired, None, TICKS, "a retired directory row");

    let other = InstanceId::new("i-0fedcba9876543210").unwrap();
    let ended = |instance| Instance {
        instance,
        state: InstanceState::Terminated,
        system_check: StatusCheck::NotApplicable,
        instance_check: StatusCheck::NotApplicable,
    };
    cell.fixture.world.instances.push(ended(other));
    none_over(&mut cell, None, TICKS, "another instance of the host");
    listed(&mut cell, bound, InstanceState::Stopped);
    none_over(&mut cell, None, TICKS, "a stopped instance");
    let stopped = surveyed(&mut cell, None);
    assert_eq!(
        owner_verdict(&stopped),
        HostEvidence::Lost,
        "a stopped and silent owner"
    );
    assert!(cell.zone.evidence(&stopped, id(1)).is_none());
    cell.now_us += 10 * S;

    listed(&mut cell, bound, InstanceState::Terminated);
    cell.fixture.world.faults.instances = true;
    none_over(&mut cell, None, 2, "a failed listing");
    cell.fixture.world.faults.instances = false;
    cell.fixture.world.faults.late.0 = true;
    none_over(&mut cell, None, 2, "a late listing");
    cell.fixture.world.faults.late.0 = false;
    cell.fixture.world.faults.reports = (1..=HOSTS).map(host).collect();
    let whole = surveyed(&mut cell, None);
    let evidence = cell.zone.evidence(&whole, id(1));
    provisions(&cell, evidence, "the first whole listing, no report read");
    cell.now_us += 10 * S;
    cell.fixture.world.faults.instances = true;
    none_over(&mut cell, None, 1, "a failed listing behind a whole one");
    assert!(
        cell.zone.evidence(&whole, id(1)).is_none(),
        "a survey that a later one replaced"
    );
    cell.fixture.world.faults.instances = false;
    cell.fixture.world.faults.late.0 = true;
    none_over(&mut cell, None, 1, "a late listing behind a whole one");
    cell.fixture.world.faults.late.0 = false;

    edit(&cell, |record| ShardRecord {
        binding: Some(TenureBinding {
            instance: other,
            ..record.binding.unwrap()
        }),
        ..record
    });
    let evidence = next(&mut cell, None);
    provisions(&cell, evidence, "a binding the directory names for no host");
    cell.fixture.world.instances.push(Instance {
        state: InstanceState::Running,
        ..ended(other)
    });
    none_over(&mut cell, None, 2, "two rows of one instance that differ");
    cell.clean();
}

#[test]
fn an_ended_instance_at_attempt_0_is_evidence_where_the_first_attach_event_names_it() {
    for named in [true, false] {
        let mut cell = single_cell(Reach::Instance, None);
        edit(&cell, |record| ShardRecord {
            attempts: 0,
            binding: None,
            ..record
        });
        let bound = instance(owner_host());
        rewrite::<VolumeRecord>(cell.store(), Key::Volume(volume(1)), |mut held| {
            held.events.truncate(1);
            held.next = 1;
            held.pairs.clear();
            held.events[0].instance = named.then_some(bound);
            held
        });
        assert!(cell.volume(1).attached_once(owner_of(1, HOSTS)), "premise");
        none_over(&mut cell, None, 3, "a running instance");
        listed(&mut cell, owner_host(), InstanceState::Terminated);
        let evidence = next(&mut cell, None);
        match named {
            true => provisions(&cell, evidence, "the event names the instance"),
            false => assert!(evidence.is_none(), "the event names none"),
        }
    }
}

fn unvalued() -> VolumeCondition {
    condition(ListedVolumeState::Error, VolumeStatus::InsufficientData)
}

#[test]
fn a_late_listing_of_volumes_is_no_view_of_an_attached_volume_s_error_run() {
    let mut cell = single_cell(Reach::Attached, labeled(LabelState::Committed));
    none_over(&mut cell, None, 4, "the volume whole");
    listed(&mut cell, owner_host(), InstanceState::Terminated);
    cell.fixture.world.volume(volume(1), error());
    cell.fixture.world.faults.late.1 = true;
    none_over(&mut cell, None, 4, "late listings that show the error");
    cell.fixture.world.faults.late.1 = false;
    none_over(&mut cell, None, 2, "two views in time behind them");
    let evidence = next(&mut cell, None);
    provisions(&cell, evidence, "the third view in time");
    cell.clean();
}

#[test]
fn a_parked_entry_counts_on_attached_reach_only_where_the_listing_shows_the_volume() {
    type Fault = fn(&mut Cell);
    let faults: [(&str, Fault); 3] = [
        ("a late listing of volumes", |cell| {
            cell.fixture.world.faults.late.1 = true;
        }),
        ("a whole listing without the volume", |cell| {
            let volumes = &mut cell.fixture.world.volumes;
            volumes.retain(|listed| listed.volume != volume(1));
        }),
        ("a failed listing of volumes", |cell| {
            cell.fixture.world.faults.volumes = true;
        }),
    ];
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = single_cell(reach, labeled(LabelState::Pending));
        let own = Some(parked(&cell, Metadata::OtherDevice));
        assert!(next(&mut cell, own).is_none(), "{reach:?}: a first report");
        for (row, fault) in faults {
            let row = format!("{reach:?}: {row}");
            let evidence = next(&mut cell, own);
            provisions(&cell, evidence, &format!("{row}: ahead of it"));
            let whole = cell.fixture.world.volumes.clone();
            fault(&mut cell);
            let evidence = next(&mut cell, own);
            assert_eq!(evidence.is_some(), reach == Reach::Instance, "{row}");
            cell.fixture.world.volumes = whole;
            cell.fixture.world.faults.volumes = false;
            cell.fixture.world.faults.late.1 = false;
        }
        cell.fixture.world.faults.late.0 = true;
        let row = format!("{reach:?}: a late listing of instances");
        none_over(&mut cell, own, 1, &row);
        cell.fixture.world.faults.late.0 = false;
        let evidence = next(&mut cell, own);
        provisions(&cell, evidence, &format!("{row}: behind it"));
        cell.clean();
    }
}

#[test]
fn a_failed_volume_with_no_status_is_evidence_behind_its_run_and_beside_a_second_fact_alone() {
    let committed = labeled(LabelState::Committed);
    let mut cell = single_cell(Reach::Attached, committed);
    let serving = VolumeEntry {
        serving: Some(crate::failover::serving::State::Serving),
        metadata: Some(Metadata::Open),
        phase: Some(OwnerPhase::Serving),
        ended: None,
        ..parked(&cell, Metadata::Open)
    };
    cell.fixture.world.volume(volume(1), unvalued());
    let row = "a failed volume beside an owner that serves";
    none_over(&mut cell, Some(serving), 2 * TICKS, row);
    cell.fixture.world.volume(volume(1), in_use());
    listed(&mut cell, owner_host(), InstanceState::Terminated);
    let row = "an ended instance beside a whole volume";
    none_over(&mut cell, None, 2 * TICKS, row);

    for (ended, failed, neighbor) in [
        (true, unvalued(), error()),
        (false, unvalued(), error()),
        (true, error(), error()),
        (false, error(), error()),
        (true, unvalued(), unvalued()),
        (false, unvalued(), unvalued()),
    ] {
        let mut cell = single_cell(Reach::Attached, committed);
        let own = (!ended).then(|| parked(&cell, Metadata::BlankDevice));
        let row = format!(
            "beside the ended instance: {ended}, {:?} beside {:?}",
            failed.status, neighbor.status
        );
        let (held_back, shown) = match ended {
            true => (InstanceState::Terminated, InstanceState::Terminated),
            false => (InstanceState::Stopping, InstanceState::Running),
        };
        listed(&mut cell, owner_host(), held_back);
        none_over(&mut cell, own, 30, &row);
        cell.fixture.world.volume(volume(2), neighbor);
        none_over(&mut cell, own, 4, &format!("{row}: the volume whole"));
        listed(&mut cell, owner_host(), shown);
        cell.fixture.world.volume(volume(1), failed);
        let beside = |cell: &mut Cell| {
            let survey = surveyed(cell, own);
            let judged = judgement(&survey);
            let failing = [Some(Health::Impaired), Some(Health::Lost)];
            assert!(failing.contains(&judged.health), "{row}: {judged:?}");
            let evidence = cell.zone.evidence(&survey, id(1));
            cell.now_us += 10 * S;
            (evidence, judged.streak)
        };
        for view in 1..3 {
            let (early, streak) = beside(&mut cell);
            assert!(streak > 3, "{row}: premise: the views alone fill a run");
            assert!(early.is_none(), "{row}: view {view}");
        }
        let (held, _) = beside(&mut cell);
        let decision = lost(&cell, held, &row);
        assert!(
            matches!(decision, Decision::Hold(Some(_))),
            "{row}: held beside another impaired volume: {decision:?}"
        );
        cell.faults.borrow_mut().unread = Some(Key::Shard(id(2)));
        let (unread, _) = beside(&mut cell);
        cell.faults.borrow_mut().unread = None;
        assert!(unread.is_none(), "{row}: a shard unread");
        for view in 1..3 {
            let (early, _) = beside(&mut cell);
            assert!(early.is_none(), "{row}: view {view} behind it");
        }
        let (held, _) = beside(&mut cell);
        let decision = lost(&cell, held, &row);
        assert!(
            matches!(decision, Decision::Hold(Some(_))),
            "{row}: held again: {decision:?}"
        );
        cell.fixture.world.volume(volume(2), in_use());
        let (again, _) = beside(&mut cell);
        provisions(&cell, again, &format!("{row}: released"));
        cell.clean();
    }
}

#[test]
fn a_failed_volume_of_a_shared_shard_with_no_status_is_lost_at_its_second_listing_and_replaced() {
    let mut cell = lost_owner(Reach::Shared, false);
    cell.fixture.world.volume(volume(1), unvalued());
    let (surveys, before) = run(&mut cell);
    let read: Vec<_> = (surveys[..2].iter())
        .map(|survey| (judgement(survey).health, judgement(survey).complete))
        .collect();
    let expected = [(Some(Health::Impaired), true), (Some(Health::Lost), true)];
    assert_eq!(read, expected);
    assert!(!replaces(&surveys[..1], 1), "one listing plans nothing");
    assert!(replaces(&surveys, 1));
    assert!(written(&cell, &before).contains(&Key::Replacement(id(1))));
}

#[test]
fn negative_control_a_listing_that_reads_a_stopped_instance_as_ended() {
    let evidence = with_plant(Plant::ReadsStoppedAsEnded, || {
        let mut cell = single_cell(Reach::Instance, labeled(LabelState::Committed));
        listed(&mut cell, owner_host(), InstanceState::Stopped);
        next(&mut cell, None)
    });
    assert!(evidence.is_some(), "the planted reading admits a stop");
}

fn lost_owner(reach: Reach, unlisted: bool) -> Cell {
    let cell = Cell::new(HOSTS, 1);
    let attempts = cell.shard(1).attempts;
    lost_owner_at(cell, reach, unlisted, attempts)
}

fn lost_owner_at(mut cell: Cell, reach: Reach, unlisted: bool, attempts: u32) -> Cell {
    rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
        reach,
        attempts,
        ..record
    });
    assert_eq!(
        (cell.shard(1).reach, cell.shard(1).attempts),
        (reach, attempts)
    );
    cell.lose(owner_of(1, HOSTS).get());
    match unlisted {
        true => (cell.fixture.world.volumes).retain(|listed| listed.volume != volume(1)),
        false => cell.fixture.world.volume(volume(1), error()),
    }
    cell
}

fn run(cell: &mut Cell) -> (Vec<Survey>, BTreeMap<Key, usize>) {
    let before = commits(cell);
    let surveys = (0..TICKS).map(|_| cell.tick().0).collect();
    (surveys, before)
}

#[test]
fn the_loop_plans_nothing_for_a_single_reach_shard_whose_owner_is_lost() {
    for reach in [Reach::Instance, Reach::Attached] {
        for unlisted in [false, true] {
            for attempts in [0, 1] {
                let context = format!("{reach:?} unlisted {unlisted} attempts {attempts}");
                let fresh = Cell::new(HOSTS, 1);
                let mut cell = lost_owner_at(fresh, reach, unlisted, attempts);
                let (surveys, before) = run(&mut cell);
                for (tick, survey) in surveys.iter().enumerate() {
                    assert_no_plan(survey, &format!("{context} tick {tick}"));
                }
                assert_no_writes(&cell, &before, &context);
                let last = surveys.last().unwrap();
                assert!(last.observation().complete.store, "every shard read");
                assert!(!last.plan().holds.warm_up);
                if !unlisted {
                    let run = loss_run(cell.bounds.config().loss_ticks);
                    assert!(
                        judgement(last).streak >= run,
                        "{context}: {:?}",
                        judgement(last)
                    );
                    let row = last.plan().shards.iter().find(|plan| plan.shard == id(1));
                    assert_eq!(
                        (judgement(last).health, row.map(|row| row.state)),
                        (Some(Health::Lost), Some(ShardState::LossUnconfirmed)),
                        "{context}: the row of a retained shard behind its complete loss run"
                    );
                }
                cell.clean();
            }
        }
    }
}

#[test]
fn the_same_fixture_with_shared_reach_plans_the_replacement() {
    let mut cell = lost_owner(Reach::Shared, false);
    let (surveys, before) = run(&mut cell);
    let replacing = surveys.iter().any(|survey| {
        let row = survey.plan().shards.iter().find(|plan| plan.shard == id(1));
        row.is_some_and(|row| row.state == ShardState::Replacing { phase: Phase::Open })
    });
    assert!(replacing);
    assert!(replaces(&surveys, 1));
    assert!(written(&cell, &before).contains(&Key::Replacement(id(1))));
}

#[test]
#[should_panic(expected = "a single-reach shard plans no step: planted")]
fn a_survey_row_planted_as_replacing_trips_the_loop_check() {
    let mut cell = lost_owner(Reach::Instance, false);
    let (surveys, _) = run(&mut cell);
    let mut planted = surveys.last().unwrap().clone();
    assert!(
        planned(&planted).is_empty(),
        "the unplanted survey plans nothing"
    );
    let row = planted
        .edit()
        .plan
        .shards
        .iter_mut()
        .find(|plan| plan.shard == id(1));
    row.unwrap().state = ShardState::Replacing { phase: Phase::Open };
    assert_no_plan(&planted, "planted");
}

/// Negative control for the store check: a census entry written for the single-reach shard shows as a written key.
#[test]
#[should_panic(expected = "a single-reach shard writes no record: planted census")]
fn negative_control_a_planted_census_entry_trips_the_store_check() {
    let mut cell = lost_owner(Reach::Instance, false);
    let before = commits(&cell);
    let record = cell.shard(1);
    let census = Population { cap: 8 }
        .admit(
            &Census::empty(ZONE),
            &record,
            &crate::failover::standbys::tests::roomy(crate::failover::sim::host(3)),
            Attach::Open,
            |_| None,
            |_| false,
        )
        .unwrap()
        .unwrap();
    let mut client = crate::storage::store_tests::client(cell.store());
    client.create(Key::Standbys(ZONE), census).unwrap();
    cell.tick();
    assert_no_writes(&cell, &before, "planted census");
}

fn states(surveys: &[Survey], number: u32) -> Vec<ShardState> {
    let state = |survey: &Survey| super::survey::state_of(survey.plan(), number).0;
    surveys.iter().map(state).collect()
}

#[test]
fn an_unlisted_volume_leaves_a_shared_shard_its_fresh_need_and_a_single_reach_shard_none() {
    let mut shared = lost_owner(Reach::Shared, true);
    let (surveys, _) = run(&mut shared);
    assert!(
        states(&surveys, 1).contains(&ShardState::NoCandidate),
        "{:?}",
        states(&surveys, 1)
    );
    for reach in [Reach::Instance, Reach::Attached] {
        let mut single = lost_owner(reach, true);
        let (surveys, _) = run(&mut single);
        let warming = |survey: &Survey| survey.plan().holds.warm_up;
        let state = |survey: &Survey| super::survey::state_of(survey.plan(), 1);
        let seen: Vec<_> = surveys.iter().map(|s| (warming(s), state(s))).collect();
        let named = |&(warming, row): &(bool, _)| match warming {
            true => row == (ShardState::Protected, None),
            false => row == NAMED,
        };
        assert!(seen.iter().all(named), "{reach:?}: {seen:?}");
        let row = |survey: &Survey| {
            let rows = &survey.status().shards;
            let row = rows.iter().find(|row| row.shard == id(1)).unwrap();
            (row.exposure_us, row.overdue)
        };
        let exposures: Vec<_> = surveys.iter().map(row).collect();
        assert!(
            exposures.iter().all(|read| *read == (None, false)),
            "{reach:?}: {exposures:?}"
        );
        assert_eq!(
            single.zone.survey.exposure.of(id(1), single.now_us),
            None,
            "{reach:?}"
        );
    }
}

/// `cut_off` models shard 1 at `reach` and `attempts` over a healthy volume, with a silent owner whose instance lists
/// `state` and both status checks at `check`.
fn cut_off(reach: Reach, attempts: u32, (state, check): (InstanceState, StatusCheck)) -> Cell {
    let mut cell = Cell::new(HOSTS, 1);
    rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
        reach,
        attempts,
        ..record
    });
    let owner = owner_of(1, HOSTS).get();
    let mut listed = cell.fixture.world.instances.iter_mut();
    let row = listed.find(|row| row.instance == instance(owner)).unwrap();
    (row.state, row.system_check, row.instance_check) = (state, check, check);
    cell.silent.push(owner);
    cell
}

/// Runs `ticks` rounds and asserts that shard 1 reads `NAMED` and counts as `Blocked` exactly on the surveys outside
/// warm-up, that its plan is empty on every survey, and that the store's commit counts stand. `named_rounds` returns
/// the owner's verdicts in order, collapsing consecutive duplicates.
fn named_rounds(cell: &mut Cell, ticks: usize, context: &str) -> Vec<HostEvidence> {
    let blocked = CLASSES.iter().position(|class| *class == Class::Blocked);
    let (blocked, before) = (blocked.unwrap(), commits(cell));
    let mut verdicts = Vec::new();
    for tick in 0..ticks {
        let context = format!("{context} tick {tick}");
        let ran = super::slot_host::part_tick(cell);
        cell.actuate(&ran.survey);
        cell.after_actuate();
        assert_no_plan(&ran.survey, &context);
        let row = super::survey::state_of(ran.survey.plan(), 1);
        let named = !ran.survey.plan().holds.warm_up;
        assert_eq!(row == NAMED, named, "{context}: {row:?}");
        assert_eq!(ran.part.classes[blocked], u32::from(named), "{context}");
        verdicts.push(verdict(ran.survey.observation(), owner_of(1, HOSTS).get()));
    }
    assert_no_writes(cell, &before, context);
    verdicts.dedup();
    verdicts
}

#[test]
fn a_host_cut_off_for_an_hour_with_impaired_checks_names_its_single_reach_shard_and_writes_nothing()
{
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = cut_off(reach, 1, (InstanceState::Running, StatusCheck::Impaired));
        let context = format!("a lost host read as a lost disk, {reach:?}");
        let verdicts = named_rounds(&mut cell, 360, &context);
        assert_eq!(verdicts, [HostEvidence::Unknown, HostEvidence::Lost]);
        cell.clean();
    }
}

#[test]
fn a_stopped_owner_past_its_dwell_and_an_ended_one_name_their_single_reach_shard_and_write_nothing()
{
    for reach in [Reach::Instance, Reach::Attached] {
        for state in [InstanceState::Stopped, InstanceState::Terminated] {
            for end in [NARROW_END, NARROW_END + 1] {
                let mut cell = cut_off(reach, 1, (state, StatusCheck::NotApplicable));
                chain_ending_at(&cell, end);
                let context = format!("a stop read as a lost disk, {reach:?} {state:?} {end:#x}");
                let verdicts = named_rounds(&mut cell, TICKS, &context);
                assert_eq!(verdicts, [HostEvidence::Unknown, HostEvidence::Lost]);
                cell.clean();
            }
        }
    }
}

#[test]
fn a_silent_host_names_its_single_reach_shard_at_attempt_zero() {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = cut_off(reach, 0, (InstanceState::Running, StatusCheck::Ok));
        let context = format!("the reading behind the return for E = 0, {reach:?}");
        let verdicts = named_rounds(&mut cell, TICKS, &context);
        assert_eq!(verdicts, [HostEvidence::Unknown]);
        cell.clean();
    }
}

#[test]
fn a_live_owner_s_single_reach_shard_reads_initial_at_attempt_zero_and_protected_above() {
    let rows = [(0, ShardState::Initial), (1, ShardState::Protected)];
    for reach in [Reach::Instance, Reach::Attached] {
        for (attempts, state) in rows {
            let mut cell = cut_off(reach, attempts, (InstanceState::Running, StatusCheck::Ok));
            cell.silent.clear();
            let (surveys, before) = run(&mut cell);
            let seen = states(&surveys, 1);
            assert!(
                seen.iter().all(|read| *read == state),
                "a reading of the reach alone, {reach:?}: {seen:?}"
            );
            assert_no_writes(&cell, &before, &format!("{reach:?} attempts {attempts}"));
            cell.clean();
        }
    }
}

#[test]
fn a_restarted_loop_names_no_single_reach_shard_before_its_warm_up_ends() {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = cut_off(reach, 1, (InstanceState::Running, StatusCheck::Ok));
        for loops in 0..2 {
            let (surveys, _) = run(&mut cell);
            let warming = (surveys.iter()).take_while(|survey| survey.plan().holds.warm_up);
            let warming = warming.count();
            let seen = states(&surveys, 1);
            let (warm, after) = seen.split_at(warming);
            assert!(
                !warm.is_empty() && !after.is_empty(),
                "{reach:?}: {warming}"
            );
            assert!(
                warm.iter().all(|state| *state == ShardState::Protected),
                "a reading in warm-up, {reach:?} loop {loops}: {warm:?}"
            );
            assert!(after.iter().all(|state| *state == NAMED.0), "{after:?}");
            cell.restart();
        }
    }
}

#[test]
fn a_host_that_reports_again_returns_its_single_reach_shard_to_protected_on_the_next_survey() {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = cut_off(reach, 1, (InstanceState::Running, StatusCheck::Ok));
        let silent = std::mem::take(&mut cell.silent);
        let row = |survey: &Survey| super::survey::state_of(survey.plan(), 1);
        let protected = (ShardState::Protected, None);
        assert_eq!(run(&mut cell).0.last().map(row), Some(protected));
        cell.silent = silent;
        assert_eq!(run(&mut cell).0.last().map(row), Some(NAMED), "{reach:?}");
        cell.silent.clear();
        let back = row(&cell.tick().0);
        assert_eq!(
            back, protected,
            "a reading kept past the silence, {reach:?}"
        );
        cell.clean();
    }
}

#[test]
fn a_tick_with_no_instance_listing_names_a_silent_owner_s_shard_and_leaves_an_answering_one_s_protected()
 {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = cut_off(reach, 1, (InstanceState::Running, StatusCheck::Ok));
        let silent = std::mem::take(&mut cell.silent);
        run(&mut cell);
        cell.fixture.world.faults.instances = true;
        for (silent, state) in [(Vec::new(), ShardState::Protected), (silent, NAMED.0)] {
            cell.silent = silent;
            let last = run(&mut cell).0.pop().unwrap();
            let owner = verdict(last.observation(), owner_of(1, HOSTS).get());
            assert_eq!(owner, HostEvidence::Unknown);
            let read = states(&[last], 1);
            assert_eq!(read, [state], "a failed listing read as silence, {reach:?}");
        }
        cell.clean();
    }
}

#[test]
fn a_shared_shard_on_the_same_lost_host_keeps_its_rows_and_steps_beside_a_single_reach_one() {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = Cell::new(2, 3);
        with_reach(&cell, reach);
        let (lost, target) = (cell.shard(1).owner, Target::of(&cell.shard(3)));
        assert_eq!(target.owner, lost);
        cell.lose(lost.get());
        let (surveys, _) = run(&mut cell);
        let mut rows: Vec<_> = (surveys.iter())
            .map(|survey| super::survey::state_of(survey.plan(), 3))
            .collect();
        rows.dedup();
        let (shard, host, need) = (id(3), crate::failover::sim::host(1), Need::Fresh);
        let enrolling = |phase| (ShardState::Enrolling { need, phase, host }, None);
        let expected = [
            (ShardState::OwnerUnknown, Some(Blocker::OwnerNotReady)),
            enrolling(EnrollPhase::Unreserved),
            enrolling(EnrollPhase::Reserved),
            enrolling(EnrollPhase::Recorded),
            enrolling(EnrollPhase::Enrolled),
            (ShardState::Protected, Some(Blocker::QuorumUnreachable)),
        ];
        assert_eq!(rows, expected, "a reading with no reach, {reach:?}");
        let steps = surveys.iter().flat_map(|survey| &survey.plan().steps);
        let steps: Vec<_> = steps.filter(|step| step.shard() == shard).collect();
        let expected = [
            &Step::Reserve {
                shard,
                host,
                target,
            },
            &Step::RecordAttach {
                shard,
                host,
                target,
            },
            &Step::Attach {
                shard,
                host,
                target,
            },
            &Step::Designate {
                shard,
                host,
                target,
            },
        ];
        assert_eq!(steps, expected, "{reach:?}");
        assert_eq!(states(&surveys, 1).last(), Some(&NAMED.0), "{reach:?}");
        cell.clean();
    }
}

fn seed_receipt(cell: &Cell, phase: Phase) -> crate::failover::loss::Receipt {
    let record = cell.shard(1);
    let next = record.generation.get().checked_add(1).unwrap();
    let receipt = crate::failover::loss::Receipt {
        request: crate::failover::loss::Request {
            namespace: record.namespace,
            shard: id(1),
            generation: crate::net::ownership::ShardGeneration::new(next).unwrap(),
        },
        layout: crate::failover::sim::layout(),
        attempt: 1,
        phase,
        held: false,
        released: false,
        fence: None,
        cause: crate::failover::loss::Cause::Loss,
        judged: None,
    };
    let mut client = super::actuate::reconciler_client(cell.store());
    client
        .create(Key::Replacement(id(1)), receipt.clone())
        .unwrap();
    receipt
}

fn store_created(cell: &mut Cell, phase: Phase) {
    if let Phase::Created(made) = phase {
        let layout = crate::failover::sim::layout();
        let mut reconciler = super::observe::reconciler(cell.store());
        reconciler
            .provision(id(1), made, layout, Reach::Shared)
            .unwrap();
        cell.fixture.world.volume(made, in_use());
    }
}

fn replaces(surveys: &[Survey], number: u32) -> bool {
    let replace = |step: &Step| matches!(step, Step::Replace { shard, .. } if *shard == id(number));
    (surveys.iter()).any(|survey| survey.plan().steps.iter().any(replace))
}

#[test]
fn a_stored_receipt_beside_a_single_reach_shard_drives_no_replacement() {
    for reach in [Reach::Instance, Reach::Attached] {
        for phase in [Phase::Open, Phase::Issued, Phase::Created(volume(9))] {
            let mut cell = lost_owner(reach, false);
            let seeded = seed_receipt(&cell, phase);
            store_created(&mut cell, phase);
            let (surveys, before) = run(&mut cell);
            for (tick, survey) in surveys.iter().enumerate() {
                assert_no_plan(survey, &format!("{reach:?} {phase:?} tick {tick}"));
            }
            let last = surveys.last().unwrap();
            assert!(
                last.observation().complete.store,
                "{reach:?} {phase:?}: every shard read"
            );
            judgement(last);
            assert_no_writes(&cell, &before, &format!("{reach:?} {phase:?}"));
            assert_eq!(cell.fixture.world.provider.calls, 0, "{reach:?} {phase:?}");
            let held = cell
                .store()
                .0
                .borrow()
                .current(&Key::Replacement(id(1)))
                .cloned();
            let stored = crate::failover::loss::Receipt::decode(&held.unwrap().value).unwrap();
            assert_eq!(stored, seeded, "{reach:?} {phase:?}");
            cell.clean();
        }
    }
}

#[test]
fn the_same_stored_receipt_beside_a_shared_shard_drives_the_replacement() {
    let mut cell = lost_owner(Reach::Shared, false);
    seed_receipt(&cell, Phase::Open);
    let (surveys, before) = run(&mut cell);
    assert!(replaces(&surveys, 1));
    assert!(cell.fixture.world.provider.calls > 0);
    assert!(written(&cell, &before).contains(&Key::Replacement(id(1))));
}

fn beside_a_lost_shared_shard(reach: Reach, unlisted: bool) -> Cell {
    let mut cell = Cell::new(HOSTS, 2);
    with_reach(&cell, reach);
    cell.lose(owner_of(2, HOSTS).get());
    cell.fixture.world.volume(volume(2), error());
    match unlisted {
        true => (cell.fixture.world.volumes).retain(|listed| listed.volume != volume(1)),
        false => cell.fixture.world.volume(volume(1), error()),
    }
    cell
}

#[test]
fn an_unlisted_instance_device_leaves_a_lost_shared_neighbor_its_replacement() {
    let mut cell = beside_a_lost_shared_shard(Reach::Instance, true);
    let (surveys, before) = run(&mut cell);
    assert!(replaces(&surveys, 2));
    let open = ShardState::Replacing { phase: Phase::Open };
    assert!(states(&surveys, 2).contains(&open));
    assert!(cell.fixture.world.provider.calls > 0);
    let moved = written(&cell, &before);
    let own = [
        Key::Shard(id(1)),
        Key::Replacement(id(1)),
        Key::Volume(cell.shard(1).active),
    ];
    assert!(
        own.iter().all(|key| !moved.contains(key)),
        "shard 1 keeps its records: {moved:?}"
    );
    assert_eq!(cell.shard(1).reach, Reach::Instance);
}

#[test]
fn an_unlisted_or_impaired_attached_volume_holds_a_lost_shared_neighbor() {
    for (unlisted, held) in [
        (true, ShardState::LossUnconfirmed),
        (false, ShardState::ReplacementHeld),
    ] {
        let mut cell = beside_a_lost_shared_shard(Reach::Attached, unlisted);
        let (surveys, _) = run(&mut cell);
        let seen = states(&surveys, 2);
        assert!(seen.contains(&held), "unlisted {unlisted}: {seen:?}");
        let open = ShardState::Replacing { phase: Phase::Open };
        assert!(!seen.contains(&open), "unlisted {unlisted}: {seen:?}");
        assert_eq!(cell.fixture.world.provider.calls, 0, "unlisted {unlisted}");
        cell.clean();
    }
}

#[test]
fn a_volume_that_names_an_attached_shard_counts_for_its_neighbor_and_not_for_its_own_shard() {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    let others = |cell: &mut Cell| {
        let survey = cell.tick().0;
        [1, 2].map(|number| records(&survey, number).judgement.others)
    };
    let beside_a_new_volume = |phase: Phase| {
        let mut cell = attached_pair(3);
        let layout = crate::failover::sim::layout();
        let mut reconciler = super::observe::reconciler(cell.store());
        (reconciler.provision(id(1), volume(9), layout, Reach::Shared)).unwrap();
        cell.fixture.world.volume(volume(9), impaired);
        seed_receipt(&cell, phase);
        cell
    };
    for phase in [Phase::Issued, Phase::Created(volume(9))] {
        let mut cell = beside_a_new_volume(phase);
        assert_eq!(others(&mut cell), [0, 2], "{phase:?}");
    }
    let mut shared = beside_a_new_volume(Phase::Issued);
    with_reach(&shared, Reach::Shared);
    rewrite::<VolumeRecord>(shared.store(), Key::Volume(volume(9)), |held| {
        VolumeRecord {
            state: VolumeState::Active,
            ..held
        }
    });
    assert_eq!(others(&mut shared), [1, 2], "a Shared shard counts it");

    let mut flipped = beside_a_new_volume(Phase::Created(volume(9)));
    rewrite::<VolumeRecord>(flipped.store(), Key::Volume(volume(1)), |held| {
        VolumeRecord {
            shard: Some(id(1)),
            ..held
        }
    });
    rewrite::<ShardRecord>(flipped.store(), Key::Shard(id(1)), |record| ShardRecord {
        generation: ShardGeneration::new(record.generation.get() + 1).unwrap(),
        active: volume(9),
        ..record
    });
    flipped.fixture.world.volume(volume(9), in_use());
    flipped.fixture.world.volume(volume(1), impaired);
    flipped.fixture.world.volume(volume(2), error());
    assert_eq!(others(&mut flipped), [1, 1], "the displaced volume");
}

#[test]
fn a_listed_row_in_error_under_an_instance_devices_name_holds_a_lost_shared_neighbor() {
    let mut cell = beside_a_lost_shared_shard(Reach::Instance, false);
    let (surveys, _) = run(&mut cell);
    let seen = states(&surveys, 2);
    assert!(seen.contains(&ShardState::ReplacementHeld), "{seen:?}");
    let open = ShardState::Replacing { phase: Phase::Open };
    assert!(!seen.contains(&open), "{seen:?}");
    assert_eq!(cell.fixture.world.provider.calls, 0);
    cell.clean();
}

#[test]
fn a_stored_receipt_beside_a_single_reach_shard_takes_no_hold_while_a_neighbor_is_lost() {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = beside_a_lost_shared_shard(reach, false);
        let seeded = seed_receipt(&cell, Phase::Open);
        let (surveys, before) = run(&mut cell);
        for (tick, survey) in surveys.iter().enumerate() {
            assert_no_plan(survey, &format!("{reach:?} tick {tick}"));
        }
        let moved = written(&cell, &before);
        let own = [
            Key::Shard(id(1)),
            Key::Replacement(id(1)),
            Key::Volume(cell.shard(1).active),
        ];
        assert!(
            own.iter().all(|key| !moved.contains(key)),
            "{reach:?}: shard 1 keeps its records: {moved:?}"
        );
        let held = (cell.store().0.borrow())
            .current(&Key::Replacement(id(1)))
            .cloned();
        let stored = crate::failover::loss::Receipt::decode(&held.unwrap().value).unwrap();
        assert_eq!(stored, seeded, "{reach:?}");
        assert!(!stored.held, "{reach:?}");
        cell.clean();
    }
}

fn attaching(step: &Step) -> bool {
    matches!(step, Step::Attach { .. })
}

fn attach_of(outcomes: &[Outcome]) -> Outcome {
    *(outcomes.iter())
        .find(|outcome| attaching(&outcome.step))
        .expect("the survey planned a standby attach")
}

#[test]
fn a_standby_attach_planned_before_the_record_reads_single_reach_sends_no_request() {
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut cell = Cell::new(HOSTS, 1);
        let survey = cell.planned(attaching);
        with_reach(&cell, reach);
        let calls = cell.attach_calls().len();
        let before = commits(&cell);
        let outcome = attach_of(&cell.actuate(&survey));
        if reach == Reach::Shared {
            assert_eq!(outcome.verdict, Verdict::Advance);
            assert_eq!(cell.attach_calls().len(), calls + 1);
            continue;
        }
        assert_eq!(
            (outcome.verdict, outcome.reply),
            (Verdict::Wait(Reason::Moved), None),
            "{reach:?}"
        );
        assert_eq!(cell.attach_calls().len(), calls, "{reach:?}");
        assert_no_writes(&cell, &before, &format!("{reach:?}"));
        cell.clean();
    }
}

#[test]
fn a_lost_hosts_unenrolled_attach_beside_a_single_reach_record_is_left_as_recorded() {
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut config = config_of(8);
        config.attach_stuck_us = 120 * S;
        let mut cell = Cell::with(HOSTS, 1, true, config.validate().unwrap());
        cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
        let stuck = hosts_of(&cell.volume(1))[1];
        cell.unenrolled.push(stuck.get());
        assert_eq!(cell.shard(1).standby, None);
        with_reach(&cell, reach);
        cell.lose(stuck.get());
        let (surveys, before) = run(&mut cell);
        let reclaims = |survey: &Survey| {
            (survey.plan().steps.iter()).any(|step| {
                matches!(
                    step,
                    Step::End { .. } | Step::Detach { .. } | Step::ReleaseAttach { .. }
                )
            })
        };
        if reach == Reach::Shared {
            assert!(surveys.iter().any(reclaims));
            assert!(written(&cell, &before).contains(&Key::Volume(volume(1))));
            continue;
        }
        for (tick, survey) in surveys.iter().enumerate() {
            assert!(!reclaims(survey), "{reach:?} tick {tick}");
        }
        assert_no_writes(&cell, &before, &format!("{reach:?}"));
        assert_eq!(hosts_of(&cell.volume(1)).len(), 2, "{reach:?}");
        cell.clean();
    }
}

#[test]
fn a_single_reach_shard_s_unenrolled_attach_that_a_listing_shows_keeps_no_sighting() {
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut cell = Cell::with(HOSTS, 1, true, config_of(8).validate().unwrap());
        cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
        let second = hosts_of(&cell.volume(1))[1];
        cell.unenrolled.push(second.get());
        cell.run_until(40, |cell| !cell.attach_calls().is_empty());
        cell.tick();
        let seq = cell.volume(1).live(second).unwrap();
        let entry = (volume(1), seq);
        assert!(
            cell.zone.sighted.contains_key(&entry),
            "{reach:?}: under shared reach a listing that shows the instance starts the sighting"
        );
        with_reach(&cell, reach);
        cell.tick();
        assert_eq!(
            cell.zone.sighted.contains_key(&entry),
            reach == Reach::Shared,
            "{reach:?}: the first survey that reads the record keeps a sighting for shared reach alone"
        );
        cell.clean();
    }
}

type Wanted = fn(&Replaced) -> bool;

/// The first tick of the `Shared` lost-owner fixture whose replace step reports `wanted`.
fn tick_of(wanted: Wanted) -> usize {
    let mut cell = lost_owner(Reach::Shared, false);
    for tick in 0..2 * TICKS {
        let (_, outcomes) = cell.tick();
        let reported = |outcome: &Outcome| outcome.replaced.as_ref().is_some_and(wanted);
        if outcomes.iter().any(reported) {
            return tick;
        }
    }
    panic!("no replace step of the Shared fixture reported the effect");
}

#[test]
fn a_replacement_attach_planned_before_the_record_reads_single_reach_waits_moved() {
    let recorded: Wanted = |replaced| *replaced == Replaced::Recorded;
    let requested: Wanted = |replaced| matches!(replaced, Replaced::Requested(_));
    for (stage, wanted) in [("record", recorded), ("request", requested)] {
        let at = tick_of(wanted);
        for reach in [Reach::Instance, Reach::Attached] {
            let case = format!("{stage} at tick {at}, {reach:?}");
            let mut cell = lost_owner(Reach::Shared, false);
            for _ in 0..at {
                cell.tick();
            }
            let survey = cell.survey();
            with_reach(&cell, reach);
            let calls = cell.attach_calls().len();
            let before = commits(&cell);
            let outcomes = cell.actuate(&survey);
            let replace = (outcomes.iter())
                .find(|o| matches!(o.step, Step::Replace { shard, .. } if shard == id(1)))
                .expect("the survey planned the replace step");
            assert_eq!(
                (replace.verdict, replace.replaced),
                (Verdict::Wait(Reason::Moved), None),
                "{case}"
            );
            assert_eq!(cell.attach_calls().len(), calls, "{case}");
            assert_no_writes(&cell, &before, &case);
        }
    }
}

#[test]
fn a_standby_attach_planned_before_the_record_turns_wide_sends_no_request() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    for end in [NARROW_END, NARROW_END + 1] {
        let mut cell = Cell::new(HOSTS, 1);
        let survey = cell.planned(attaching);
        chain_ending_at(&cell, end);
        let calls = cell.attach_calls().len();
        let before = commits(&cell);
        let outcome = attach_of(&cell.actuate(&survey));
        if end == NARROW_END {
            assert_eq!(outcome.verdict, Verdict::Advance);
            assert_eq!(cell.attach_calls().len(), calls + 1);
            continue;
        }
        assert_eq!(
            (outcome.verdict, outcome.reply),
            (Verdict::Wait(Reason::Moved), None)
        );
        assert_eq!(cell.attach_calls().len(), calls);
        assert_no_writes(&cell, &before, "wide");
        cell.clean();
    }
}

#[test]
fn a_replacement_attach_planned_before_the_record_turns_wide_waits_moved() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    let recorded: Wanted = |replaced| *replaced == Replaced::Recorded;
    let requested: Wanted = |replaced| matches!(replaced, Replaced::Requested(_));
    for (stage, wanted) in [("record", recorded), ("request", requested)] {
        let at = tick_of(wanted);
        for end in [NARROW_END, NARROW_END + 1] {
            let case = format!("{stage} at tick {at}, end {end:#x}");
            let mut cell = lost_owner(Reach::Shared, false);
            for _ in 0..at {
                cell.tick();
            }
            let survey = cell.survey();
            chain_ending_at(&cell, end);
            let calls = cell.attach_calls().len();
            let before = commits(&cell);
            let outcomes = cell.actuate(&survey);
            let replace = (outcomes.iter())
                .find(|o| matches!(o.step, Step::Replace { shard, .. } if shard == id(1)))
                .expect("the survey planned the replace step");
            if end == NARROW_END {
                assert!(replace.replaced.as_ref().is_some_and(wanted), "{case}");
                continue;
            }
            assert_eq!(
                (replace.verdict, replace.replaced),
                (Verdict::Wait(Reason::Moved), None),
                "{case}"
            );
            assert_eq!(cell.attach_calls().len(), calls, "{case}");
            assert_no_writes(&cell, &before, &case);
        }
    }
}

/// A census entry for shard 1 under host 4 at the record's target, then the owner's bump, which leaves the entry at
/// an earlier `E`, and the loss of the entry's host.
fn stale_slot(cell: &mut Cell) -> Entry {
    let record = cell.shard(1);
    let census = Population { cap: 8 }
        .admit(
            &Census::empty(ZONE),
            &record,
            &crate::failover::standbys::tests::roomy(crate::failover::sim::host(4)),
            Attach::Open,
            |_| None,
            |_| false,
        )
        .unwrap()
        .unwrap();
    let mut client = crate::storage::store_tests::client(cell.store());
    client.create(Key::Standbys(ZONE), census).unwrap();
    let mut owner = owner(cell.store());
    let read = owner.read::<ShardRecord>(Key::Shard(id(1))).unwrap();
    owner.bump(&read).unwrap();
    cell.lose(4);
    census_of(cell.store()).unwrap().slot(id(1)).unwrap()
}

fn releases_slot(survey: &Survey) -> bool {
    (survey.plan().steps.iter())
        .any(|step| matches!(step, Step::Release { shard, .. } if *shard == id(1)))
}

#[test]
fn a_stale_census_entry_beside_a_single_reach_shard_is_neither_released_nor_written() {
    for reach in [Reach::Instance, Reach::Attached] {
        for unlisted in [false, true] {
            let case = format!("{reach:?} unlisted {unlisted}");
            let mut cell = lost_owner(reach, unlisted);
            let planted = stale_slot(&mut cell);
            assert_ne!(planted.target.attempts, cell.shard(1).attempts, "{case}");
            let (surveys, before) = run(&mut cell);
            for (tick, survey) in surveys.iter().enumerate() {
                assert_no_plan(survey, &format!("{case} tick {tick}"));
            }
            assert_no_writes(&cell, &before, &case);
            let last = surveys.last().unwrap();
            assert!(last.observation().complete.store && !last.plan().holds.warm_up);
            assert_eq!(
                census_of(cell.store()).unwrap().slot(id(1)),
                Some(planted),
                "{case}"
            );
            cell.clean();
        }
    }
}

#[test]
fn the_same_stale_census_entry_beside_a_shared_shard_is_released() {
    let mut cell = lost_owner(Reach::Shared, false);
    stale_slot(&mut cell);
    let (surveys, before) = run(&mut cell);
    assert!(surveys.iter().any(releases_slot));
    assert!(written(&cell, &before).contains(&Key::Standbys(ZONE)));
}

fn unnamed(survey: &Survey) -> Option<u32> {
    survey.observation().zone.as_ref().unwrap().unnamed
}

#[test]
fn a_listed_active_volume_in_error_is_no_unnamed_volume_of_a_single_reach_shard() {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = lost_owner(reach, false);
        let (surveys, _) = run(&mut cell);
        let counts: Vec<Option<u32>> = surveys.iter().map(unnamed).collect();
        assert!(
            counts.iter().all(|count| *count == Some(0)),
            "{reach:?}: {counts:?}"
        );
        cell.clean();
    }
    let mut shared = lost_owner(Reach::Shared, false);
    assert_eq!(unnamed(&shared.tick().0), Some(0));
}

#[test]
fn a_listed_impaired_active_volume_outside_an_error_run_is_no_unnamed_volume_at_any_reach() {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut cell = Cell::new(HOSTS, 1);
        with_reach(&cell, reach);
        cell.fixture.world.volume(volume(1), impaired);
        cell.fixture.world.volume(volume(7), impaired);
        let mut reconciler = super::observe::reconciler(cell.store());
        let layout = crate::failover::sim::layout();
        reconciler
            .provision(id(1), volume(7), layout, Reach::Shared)
            .unwrap();
        let (surveys, _) = run(&mut cell);
        for (tick, survey) in surveys.iter().enumerate() {
            assert_eq!(unnamed(survey), Some(1), "{reach:?} tick {tick}");
            assert!(
                !judgement(survey).complete,
                "{reach:?} tick {tick}: the call made no lookup"
            );
        }
        cell.clean();
    }
}

#[test]
fn a_created_receipts_impaired_volume_is_named_at_every_reach() {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let phase = Phase::Created(volume(9));
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = Cell::new(HOSTS, 1);
        with_reach(&cell, reach);
        seed_receipt(&cell, phase);
        store_created(&mut cell, phase);
        cell.fixture.world.volume(volume(9), impaired);
        let (surveys, _) = run(&mut cell);
        for (tick, survey) in surveys.iter().enumerate() {
            assert_eq!(unnamed(survey), Some(0), "{reach:?} tick {tick}");
            assert_no_plan(survey, &format!("{reach:?} tick {tick}"));
        }
    }
    let mut shared = Cell::new(HOSTS, 1);
    seed_receipt(&shared, phase);
    store_created(&mut shared, phase);
    shared.fixture.world.volume(volume(9), impaired);
    assert_eq!(unnamed(&shared.survey()), Some(0));
}

#[test]
fn a_later_generation_receipt_beside_a_single_reach_shard_alone_starts_no_lookup() {
    let read_by = |reach: Reach, phase: Option<Phase>| {
        let mut cell = Cell::new(HOSTS, 1);
        with_reach(&cell, reach);
        if let Some(phase) = phase {
            let seeded = seed_receipt(&cell, phase);
            assert!(seeded.request.generation > cell.shard(1).generation);
        }
        cell.fixture.world.log.borrow_mut().clear();
        let (surveys, before) = run(&mut cell);
        let context = format!("{reach:?} {phase:?}");
        for (tick, survey) in surveys.iter().enumerate() {
            assert!(!judgement(survey).complete, "{context} tick {tick}");
            assert_no_plan(survey, &format!("{context} tick {tick}"));
        }
        assert_no_writes(&cell, &before, &context);
        reads(&cell)
    };
    for reach in [Reach::Instance, Reach::Attached] {
        let alone = read_by(reach, None);
        assert!(alone.contains(&Key::Replacement(id(1))), "{reach:?}");
        for phase in [Phase::Open, Phase::Issued] {
            assert_eq!(read_by(reach, Some(phase)), alone, "{reach:?} {phase:?}");
        }
    }
    for phase in [Phase::Open, Phase::Issued] {
        let mut shared = Cell::new(HOSTS, 1);
        seed_receipt(&shared, phase);
        assert!(judgement(&shared.tick().0).complete, "{phase:?}");
    }
}

#[test]
fn the_same_created_receipt_beside_a_shared_shard_reads_replacing() {
    let phase = Phase::Created(volume(9));
    let mut cell = lost_owner(Reach::Shared, false);
    seed_receipt(&cell, phase);
    store_created(&mut cell, phase);
    let survey = cell.survey();
    assert_eq!(states(&[survey], 1), [ShardState::Replacing { phase }]);
}

/// Shard 2 `Shared` with its owner lost and its volume in error, shard 1's volume healthy, an issued receipt of a
/// later generation stored beside shard 1, and a listed volume in error that no record names.
fn issued_beside_a_lost_shared_shard(reach: Reach) -> (Cell, crate::failover::loss::Receipt) {
    let mut cell = beside_a_lost_shared_shard(reach, false);
    cell.fixture.world.volume(volume(1), in_use());
    cell.fixture.world.volume(volume(7), error());
    let seeded = seed_receipt(&cell, Phase::Issued);
    (cell, seeded)
}

#[test]
fn an_issued_receipt_beside_a_single_reach_shard_leaves_a_lost_shared_neighbor_its_replacement() {
    use crate::failover::loss::{JudgedTenure, WriterHeld};
    let key = Key::Replacement(id(1));
    for (reach, committed) in [
        (Reach::Instance, None),
        (Reach::Instance, Some(true)),
        (Reach::Instance, Some(false)),
        (Reach::Attached, None),
        (Reach::Attached, Some(true)),
        (Reach::Attached, Some(false)),
    ] {
        let context = format!("{reach:?} judged with the label committed {committed:?}");
        let (mut cell, issued) = issued_beside_a_lost_shared_shard(reach);
        let record = cell.shard(1);
        assert_eq!(
            record.label, None,
            "premise: a tenure with committed false matches the shard's label: {context}"
        );
        let seeded = Receipt {
            judged: committed.map(|committed| JudgedTenure {
                owner: record.owner,
                attempts: record.attempts,
                committed,
            }),
            ..issued
        };
        rewrite::<Receipt>(cell.store(), key, |_| seeded.clone());
        let writer_held = WriterHeld::judged();
        let (surveys, _) = run(&mut cell);
        drop(writer_held);
        let seen = states(&surveys, 2);
        let open = ShardState::Replacing { phase: Phase::Open };
        assert!(seen.contains(&open), "{context}: {seen:?}");
        assert!(cell.fixture.world.provider.calls > 0, "{context}");
        let issued = ShardState::Replacing {
            phase: Phase::Issued,
        };
        for (tick, survey) in surveys.iter().enumerate() {
            match committed {
                Some(false) => {
                    let own = |step: &&Step| step.shard() == id(1);
                    let mut steps = survey.plan().steps.iter().filter(own);
                    let waits = |step: &Step| matches!(step, Step::Replace { host: None, .. });
                    assert!(steps.all(waits), "{context} tick {tick}");
                    let row = super::survey::state_of(survey.plan(), 1);
                    let picks = !survey.plan().holds.warm_up;
                    let blocker = picks.then_some(Blocker::NoEligibleHost);
                    assert_eq!(
                        row,
                        (issued, blocker),
                        "{context} tick {tick}: no disk is listed"
                    );
                }
                _ => assert_no_plan(survey, &format!("{context} tick {tick}")),
            }
            let read = records(survey, 1).receipt.as_ref();
            assert_eq!(read, Some(&seeded), "{context} tick {tick}");
        }
        let held = cell.store().0.borrow().current(&key).cloned();
        let stored = Receipt::decode(&held.unwrap().value).unwrap();
        assert_eq!(stored, seeded, "{context}");
    }
}

#[test]
fn the_same_issued_receipt_beside_a_shared_shard_leaves_the_neighbors_loss_unconfirmed() {
    let (mut cell, _) = issued_beside_a_lost_shared_shard(Reach::Shared);
    let (surveys, _) = run(&mut cell);
    let seen = states(&surveys, 2);
    assert!(seen.contains(&ShardState::LossUnconfirmed), "{seen:?}");
    assert!(!replaces(&surveys, 2), "{seen:?}");
}

/// Returns the keys the loop read since the fixture's log was last cleared.
fn reads(cell: &Cell) -> Vec<Key> {
    let events = cell.fixture.world.events();
    let read = |seen: &Event| match seen {
        Event::Read(key) => Some(*key),
        _ => None,
    };
    events.iter().filter_map(read).collect()
}

fn omitted_after_its_receipt_read(reach: Reach, seen: Phase) -> (Cell, Vec<Survey>, Vec<Key>) {
    let mut cell = beside_a_lost_shared_shard(reach, false);
    cell.fixture.world.volume(volume(1), in_use());
    cell.fixture.world.volume(volume(7), error());
    seed_receipt(&cell, seen);
    for _ in 0..3 {
        let survey = cell.survey();
        assert_eq!(survey.observation().zone.as_ref().unwrap().shards.len(), 2);
        cell.now_us += 10 * S;
    }
    let mut reduced = cell.fixture.listing.clone().unwrap();
    reduced.shards.retain(|entry| entry.shard == id(2));
    reduced.version += 1;
    cell.fixture.listing = Some(reduced);
    rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), |receipt| Receipt {
        phase: Phase::Issued,
        ..receipt
    });
    cell.fixture.world.log.borrow_mut().clear();
    let (surveys, _) = run(&mut cell);
    for survey in &surveys {
        assert_eq!(survey.observation().zone.as_ref().unwrap().shards.len(), 1);
    }
    let read = reads(&cell);
    (cell, surveys, read)
}

/// After the directory omits an `Instance` or `Attached` shard whose receipt read `Open` or `Issued` while listed,
/// `issuers` excludes the shard and the loop's reads skip its receipt.
#[test]
fn an_omitted_single_reach_shard_whose_receipt_read_open_or_issued_is_no_remembered_issuer() {
    for reach in [Reach::Instance, Reach::Attached] {
        for seen in [Phase::Open, Phase::Issued] {
            let (cell, surveys, read) = omitted_after_its_receipt_read(reach, seen);
            let context = format!("{reach:?}, last read {seen:?}");
            assert!(!cell.zone.issuers.contains(&id(1)), "{context}");
            assert!(!read.contains(&Key::Replacement(id(1))), "{context}");
            let neighbor = states(&surveys, 2);
            assert!(replaces(&surveys, 2), "{context}: {neighbor:?}");
            assert!(
                !neighbor.contains(&ShardState::LossUnconfirmed),
                "{context}: {neighbor:?}"
            );
            assert!(cell.fixture.world.provider.calls > 0, "{context}");
            let held = (cell.store().0.borrow())
                .current(&Key::Replacement(id(1)))
                .cloned();
            let stored = Receipt::decode(&held.unwrap().value).unwrap();
            assert_eq!(stored.phase, Phase::Issued, "{context}");
        }
    }
}

/// A `Shared` shard whose receipt read `Open` or `Issued` while listed stays in `issuers` after the directory omits
/// it, and each round rereads its receipt.
#[test]
fn the_same_omitted_shared_shard_stays_a_remembered_issuer_and_leaves_the_neighbors_loss_unconfirmed()
 {
    for seen in [Phase::Open, Phase::Issued] {
        let (cell, surveys, read) = omitted_after_its_receipt_read(Reach::Shared, seen);
        assert!(cell.zone.issuers.contains(&id(1)), "last read {seen:?}");
        let rereads = (read.iter()).filter(|key| **key == Key::Replacement(id(1)));
        assert_eq!(rereads.count(), TICKS, "last read {seen:?}");
        let neighbor = states(&surveys, 2);
        assert!(
            (neighbor.iter()).all(|state| *state == ShardState::LossUnconfirmed),
            "last read {seen:?}: {neighbor:?}"
        );
        assert!(!replaces(&surveys, 2), "last read {seen:?}");
        assert_eq!(cell.fixture.world.provider.calls, 0, "last read {seen:?}");
    }
}

/// Shard 2 `Shared` with its owner lost and its volume in error, shard 1's volume healthy, and beside shard 1 a
/// receipt of a later generation that records a created volume the store holds no record of.
fn created_without_a_record_beside_a_lost_shared_shard(reach: Reach) -> Cell {
    let mut cell = beside_a_lost_shared_shard(reach, false);
    cell.fixture.world.volume(volume(1), in_use());
    seed_receipt(&cell, Phase::Created(volume(9)));
    cell
}

#[test]
fn a_created_receipt_with_no_volume_record_leaves_its_shard_unread_and_the_neighbor_waiting() {
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut cell = created_without_a_record_beside_a_lost_shared_shard(reach);
        let (surveys, _) = run(&mut cell);
        let unread = |state: &ShardState| matches!(state, ShardState::Unobserved(_));
        assert!(states(&surveys, 1).iter().all(unread), "{reach:?}");
        assert!(!replaces(&surveys, 2), "{reach:?}");
    }
}

/// A zone of two shards at one in-flight enrollment, with a census entry for shard 1 under host 5 at the record's
/// own target.
fn slot_at_target(reach: Reach) -> Cell {
    let mut config = config_of(8);
    config.enroll_inflight_max = 1;
    let cell = Cell::with(HOSTS, 2, true, config.validate().unwrap());
    with_reach(&cell, reach);
    let census = Population { cap: 8 }
        .admit(
            &Census::empty(ZONE),
            &cell.shard(1),
            &crate::failover::standbys::tests::roomy(crate::failover::sim::host(5)),
            Attach::Open,
            |_| None,
            |_| false,
        )
        .unwrap()
        .unwrap();
    let mut client = crate::storage::store_tests::client(cell.store());
    client.create(Key::Standbys(ZONE), census).unwrap();
    cell
}

fn reserves(survey: &Survey, number: u32) -> bool {
    (survey.plan().steps.iter())
        .any(|step| matches!(step, Step::Reserve { shard, .. } if *shard == id(number)))
}

#[test]
fn a_census_entry_at_the_target_of_a_single_reach_shard_holds_no_in_flight_unit() {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = slot_at_target(reach);
        let (surveys, _) = run(&mut cell);
        assert_eq!(surveys[0].plan().inflight, 0, "{reach:?}");
        assert!(
            surveys.iter().any(|survey| reserves(survey, 2)),
            "{reach:?}"
        );
        assert!(cell.shard(2).standby.is_some(), "{reach:?}");
        assert!(census_of(cell.store()).unwrap().slot(id(1)).is_some());
    }
}

#[test]
fn the_same_census_entry_beside_a_shared_shard_holds_the_in_flight_unit() {
    let mut cell = slot_at_target(Reach::Shared);
    let (surveys, _) = run(&mut cell);
    assert_eq!(surveys[1].plan().inflight, 1);
    let first = surveys.iter().position(|survey| reserves(survey, 2));
    assert!(first.is_some_and(|tick| tick > 3), "{first:?}");
}

fn without_a_candidate() -> Cell {
    let mut cell = Cell::new(HOSTS, 1);
    let record = cell.shard(1);
    assert_eq!(record.reach, Reach::Shared);
    assert!(record.attempts > 0 && record.standby.is_none());
    for number in (1..=HOSTS).map(crate::failover::sim::host) {
        if number != record.owner {
            cell.drain(number);
        }
    }
    cell
}

fn held_by_the_zone(reach: Reach) -> Cell {
    let mut cell = Cell::new(HOSTS, 1);
    with_reach(&cell, reach);
    let record = cell.shard(1);
    assert!(record.attempts > 0 && record.standby.is_none());
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.version += 1;
    listing.zone_hold = true;
    cell.fixture.listing = Some(listing);
    cell
}

/// Each `Reading` pairs shard 1's status row with the loop's exposure clock and the status part's slots at the same
/// tick.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reading {
    state: ShardState,
    blocker: Option<Blocker>,
    exposure_us: Option<u64>,
    overdue: bool,
    clock_us: Option<u64>,
    blockers: [u32; BLOCKERS],
    standby: [u32; STANDBYS.len() - 1],
    label: Option<Standby>,
    reserves: bool,
    lost: u32,
    unjudged: u32,
}

fn reading(cell: &Cell, tick: &Tick) -> Reading {
    let [_available, _impaired, lost, unjudged] = tick.part.volumes;
    let rows = &tick.survey.status().shards;
    let row = rows.iter().find(|row| row.shard == id(1)).unwrap();
    Reading {
        state: row.state,
        blocker: row.blocker,
        exposure_us: row.exposure_us,
        overdue: row.overdue,
        clock_us: cell.zone.survey.exposure.of(id(1), cell.now_us),
        blockers: tick.part.blockers,
        standby: tick.part.standby,
        label: (tick.part.rows.iter())
            .find(|row| row.shard == id(1))
            .map(|row| row.standby),
        reserves: reserves(&tick.survey, 1),
        lost,
        unjudged,
    }
}

fn readings_past_the_target(cell: &mut Cell) -> Vec<(u64, Reading)> {
    let target = cell.bounds.config().standby_target_us;
    let first_us = cell.now_us;
    let mut seen = Vec::new();
    while cell.now_us <= first_us + target + 20 * S {
        let tick = super::slot_host::part_tick(cell);
        seen.push((cell.now_us - first_us, reading(cell, &tick)));
        cell.now_us += 10 * S;
    }
    seen
}

#[test]
fn a_single_reach_shard_past_its_first_attempt_reads_protected_and_runs_no_clock() {
    let mut cell = held_by_the_zone(Reach::Shared);
    let target = cell.bounds.config().standby_target_us;
    let seen = readings_past_the_target(&mut cell);
    let past = STANDBYS.iter().position(|listed| *listed == Standby::Past);
    let past = past.unwrap();
    let unreserved = |state: ShardState| {
        matches!(
            state,
            ShardState::Enrolling {
                phase: EnrollPhase::Unreserved,
                ..
            }
        )
    };
    for (elapsed_us, read) in &seen {
        let overdue = *elapsed_us > target;
        let waits = read.state == ShardState::OwnerUnknown || unreserved(read.state);
        assert!(waits && !read.reserves, "{elapsed_us}: {read:?}");
        assert_eq!(read.exposure_us, Some(*elapsed_us), "{read:?}");
        assert_eq!(read.clock_us, Some(*elapsed_us), "{read:?}");
        assert_eq!(read.overdue, overdue, "{elapsed_us}: {read:?}");
        assert_eq!(
            read.standby[past],
            u32::from(overdue),
            "{elapsed_us}: {read:?}"
        );
    }
    assert!(seen.iter().any(|(elapsed_us, _)| *elapsed_us > target));
    let first = seen.iter().position(|(_, read)| unreserved(read.state));
    assert!(first.is_some_and(|at| { seen[at..].iter().all(|(_, read)| unreserved(read.state)) }));
    assert!(first.is_some_and(|at| seen[at].0 < target), "{first:?}");
    assert!(first.is_some_and(|at| at > 0), "{first:?}");
    cell.clean();
    let mut wrong = Vec::new();
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = held_by_the_zone(reach);
        let seen = readings_past_the_target(&mut cell);
        let protected = Reading {
            state: ShardState::Protected,
            blocker: None,
            exposure_us: None,
            overdue: false,
            clock_us: None,
            blockers: [0; BLOCKERS],
            standby: [0; STANDBYS.len() - 1],
            label: Some(Standby::Unneeded),
            reserves: false,
            lost: 0,
            unjudged: 0,
        };
        let first = seen.iter().find(|(_, read)| *read != protected);
        if let Some(first) = first {
            wrong.push((reach, first.clone()));
        }
        cell.clean();
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

fn tick_until(cell: &mut Cell, wanted: ShardState) -> Reading {
    for _ in 0..30 {
        let tick = super::slot_host::part_tick(cell);
        let read = reading(cell, &tick);
        if read.state == wanted {
            return read;
        }
        cell.now_us += 10 * S;
    }
    panic!("shard 1 reads {wanted:?} within 30 ticks");
}

#[test]
fn a_shared_shard_whose_named_standby_reads_unknown_reads_standby_unknown_with_an_open_clock() {
    let mut cell = Cell::new(HOSTS, 1);
    cell.run_until(200, Cell::designated);
    let standby = cell.shard(1).standby.unwrap();
    assert_eq!(cell.shard(1).reach, Reach::Shared);
    assert_eq!(tick_until(&mut cell, ShardState::Protected).clock_us, None);
    cell.silent.push(standby.get());
    let read = tick_until(&mut cell, ShardState::StandbyUnknown);
    assert_eq!(read.blocker, Some(Blocker::LossUnconfirmed), "{read:?}");
    assert_eq!(read.exposure_us, Some(0), "{read:?}");
    assert_eq!(read.clock_us, Some(0), "{read:?}");
    let slot = Blocker::LossUnconfirmed.position();
    assert_eq!(read.blockers[slot], 1, "{read:?}");
    assert_eq!(read.blockers.iter().sum::<u32>(), 1, "{read:?}");
    cell.now_us += 10 * S;
    let later = super::slot_host::part_tick(&mut cell);
    let later = reading(&cell, &later);
    assert_eq!(later.state, ShardState::StandbyUnknown, "{later:?}");
    assert_eq!(later.exposure_us, Some(10 * S), "{later:?}");
    cell.clean();
}

#[test]
fn an_impaired_volume_keeps_a_single_reach_shard_impaired_and_its_clock_closed_at_every_attempt() {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    for first in [false, true] {
        for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
            let case = format!("{reach:?} first attempt {first}");
            let mut cell = Cell::new(HOSTS, 1);
            rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
                reach,
                attempts: if first { 0 } else { record.attempts },
                ..record
            });
            assert_eq!(cell.shard(1).attempts == 0, first, "{case}");
            cell.fixture.world.volume(volume(1), impaired);
            let mut seen = Vec::new();
            for at in 0..4 {
                let tick = super::slot_host::part_tick(&mut cell);
                seen.push((at * 10 * S, reading(&cell, &tick)));
                cell.now_us += 10 * S;
            }
            for (elapsed_us, read) in &seen {
                let row = (read.state, read.blocker);
                let impaired = (ShardState::VolumeImpaired, Some(Blocker::VolumeImpaired));
                assert_eq!(row, impaired, "{case}: {read:?}");
                let slot = Blocker::VolumeImpaired.position();
                assert_eq!(read.blockers[slot], 1, "{case}: {read:?}");
                let shown = (read.exposure_us, read.clock_us, read.overdue);
                let open = Some(*elapsed_us);
                match reach {
                    Reach::Shared => assert_eq!(shown, (open, open, false), "{case}: {read:?}"),
                    _ => assert_eq!(shown, (None, None, false), "{case}: {read:?}"),
                }
            }
            cell.clean();
        }
    }
}

#[test]
fn a_single_reach_shards_own_unconfirmed_loss_keeps_its_state_and_reads_protected_at_the_planner() {
    use super::survey::{Scene, bounds_with, records, volume_record};
    use crate::storage::store_tests::OWNER;
    let unconfirmed = (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed));
    let held = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
    let views = [
        (false, 0, false),
        (true, 1, false),
        (true, 2, true),
        (true, 2, false),
        (false, 0, true),
    ];
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        for (attempts, others) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            for (complete, streak, confirmed) in views {
                let view = format!("complete {complete} streak {streak} confirmed {confirmed}");
                let case = format!("{reach:?} E = {attempts} others {others} {view}");
                let mut read = records(1, OWNER, None, volume_record());
                read.record.reach = reach;
                read.record.attempts = attempts;
                read.judgement = VolumeJudgement {
                    health: Some(Health::Lost),
                    others,
                    complete,
                    streak,
                    confirmed,
                };
                let plan = Scene::new(vec![read]).plan_under(&bounds_with(|_| {}));
                let row = plan.shards.iter().find(|row| row.shard == id(1)).unwrap();
                let read = (row.state, row.blocker);
                assert_eq!(row.protected, reach != Reach::Shared, "{case}");
                let decided = match others {
                    0 => complete && streak >= 2,
                    _ => confirmed,
                };
                match (decided, reach, attempts) {
                    (false, _, _) => assert_eq!(read, unconfirmed, "{case}"),
                    (true, Reach::Shared, _) if others > 0 => assert_eq!(read, held, "{case}"),
                    (true, Reach::Shared, _) => {
                        let replacing = matches!(row.state, ShardState::Replacing { .. });
                        assert!(replacing, "{case}: {read:?}");
                    }
                    (true, _, 0) => assert_eq!(read, (ShardState::Initial, None), "{case}"),
                    (true, _, _) => assert_eq!(read, (ShardState::Protected, None), "{case}"),
                }
            }
        }
    }
    let exhausted = (
        ShardState::ReplacementExhausted,
        Some(Blocker::ReplacementExhausted),
    );
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        for (attempts, confirmed) in [(0, true), (1, true), (0, false), (1, false)] {
            let case =
                format!("{reach:?} E = {attempts} confirmed {confirmed} at the last generation");
            let mut read = records(1, OWNER, None, volume_record());
            read.record.reach = reach;
            read.record.attempts = attempts;
            read.record.generation = ShardGeneration::new(u64::from(u32::MAX) - 1).unwrap();
            read.judgement = VolumeJudgement {
                health: Some(Health::Lost),
                others: 1,
                complete: false,
                streak: 0,
                confirmed,
            };
            let plan = Scene::new(vec![read]).plan_under(&bounds_with(|_| {}));
            let replaces = (plan.steps.iter()).any(|step| matches!(step, Step::Replace { .. }));
            assert!(!replaces, "{case}: {:?}", plan.steps);
            let row = plan.shards.iter().find(|row| row.shard == id(1)).unwrap();
            let read = (row.state, row.blocker);
            assert_eq!(row.protected, reach != Reach::Shared, "{case}");
            match (confirmed, reach, attempts) {
                (false, _, _) => assert_eq!(read, unconfirmed, "{case}"),
                (true, Reach::Shared, _) => assert_eq!(read, exhausted, "{case}"),
                (true, _, 0) => assert_eq!(read, (ShardState::Initial, None), "{case}"),
                (true, _, _) => assert_eq!(read, (ShardState::Protected, None), "{case}"),
            }
        }
    }
}

#[test]
fn an_owner_entrys_hold_or_retirement_request_keeps_a_single_reach_shard_protected_with_its_blocker()
 {
    use super::survey::{Scene, bounds_with, owner_entry, records, volume_record};
    use crate::failover::report::{Phase as OwnerPhase, Withdrawal};
    use crate::storage::store_tests::OWNER;
    type Change = fn(&mut VolumeEntry);
    let recorded: Change = |entry| entry.withdrawal = Some(Withdrawal::RecordedHolder);
    let device: Change = |entry| entry.phase = Some(OwnerPhase::Held);
    let flip: Change = |entry| entry.flip = true;
    let cases = [
        (recorded, ShardState::Protected, Blocker::RecordedHolderHold),
        (device, ShardState::Protected, Blocker::DeviceFailureHold),
        (
            flip,
            ShardState::RetirementRequested,
            Blocker::RetirementRequested,
        ),
    ];
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        for (change, state, blocker) in cases {
            let case = format!("{reach:?} {blocker:?}");
            let mut held = records(1, OWNER, None, volume_record());
            held.record.reach = reach;
            assert!(held.record.attempts > 0, "{case}");
            held.entries = vec![owner_entry(1, change)];
            let mut restart = held.clone();
            restart.held = true;
            let plan = Scene::new(vec![held]).plan_under(&bounds_with(|_| {}));
            let row = plan.shards.iter().find(|row| row.shard == id(1)).unwrap();
            if reach == Reach::Shared {
                let enrolls = matches!(row.state, ShardState::Enrolling { .. });
                let requested = state == ShardState::RetirementRequested;
                assert_eq!(row.blocker, Some(blocker), "{case}");
                assert_eq!(row.state == state, requested, "{case}: {:?}", row.state);
                assert!(requested || enrolls, "{case}: {:?}", row.state);
                assert!(!row.protected, "{case}");
                continue;
            }
            assert_eq!((row.state, row.blocker), (state, Some(blocker)), "{case}");
            assert!(row.protected, "{case}");
            assert!(
                plan.steps.iter().all(|step| step.shard() != id(1)),
                "{case}"
            );
            let plan = Scene::new(vec![restart]).plan_under(&bounds_with(|_| {}));
            let row = plan.shards.iter().find(|row| row.shard == id(1)).unwrap();
            let ahead = match state {
                ShardState::Protected => Blocker::RestartHeld,
                _ => blocker,
            };
            assert_eq!((row.state, row.blocker), (state, Some(ahead)), "{case}");
        }
    }
}

#[test]
fn a_clock_a_shared_record_opened_closes_at_the_first_survey_that_reads_single_reach() {
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut cell = without_a_candidate();
        let mut opened = None;
        for _ in 0..3 {
            let tick = super::slot_host::part_tick(&mut cell);
            opened = reading(&cell, &tick).clock_us;
            cell.now_us += 10 * S;
        }
        assert_eq!(opened, Some(20 * S), "{reach:?}");
        with_reach(&cell, reach);
        let tick = super::slot_host::part_tick(&mut cell);
        let read = reading(&cell, &tick);
        match reach {
            Reach::Shared => assert_eq!(read.clock_us, Some(30 * S), "{read:?}"),
            _ => {
                let row = (read.state, read.blocker, read.exposure_us, read.clock_us);
                assert_eq!(row, (ShardState::Protected, None, None, None), "{reach:?}");
                assert!(read.blockers.iter().all(|count| *count == 0), "{read:?}");
            }
        }
        cell.clean();
    }
}

type Enters = fn(&mut Cell, Reach) -> Reading;

fn enters_impaired(cell: &mut Cell, reach: Reach) -> Reading {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    cell.fixture.world.volume(volume(1), impaired);
    let opened = super::slot_host::part_tick(cell);
    assert_eq!(reading(cell, &opened).clock_us, Some(0), "{reach:?}");
    with_reach(cell, reach);
    cell.now_us += 10 * S;
    let tick = super::slot_host::part_tick(cell);
    reading(cell, &tick)
}

fn enters_requested(cell: &mut Cell, reach: Reach) -> Reading {
    let record = cell.shard(1);
    let attempts = record.attempts;
    let mut entry = super::observe::entry("vol-0a", 1, record.generation.get(), attempts);
    entry.volume = volume(1);
    entry.serving = Some(crate::failover::serving::State::Serving);
    entry.flip = true;
    let entries = [entry];
    let publisher = Some((record.owner, &entries[..]));
    let opened = super::slot_host::publishing_tick(cell, publisher);
    assert_eq!(reading(cell, &opened).clock_us, Some(0), "{reach:?}");
    with_reach(cell, reach);
    cell.now_us += 10 * S;
    let tick = super::slot_host::publishing_tick(cell, publisher);
    reading(cell, &tick)
}

fn enters_unconfirmed(cell: &mut Cell, reach: Reach) -> Reading {
    cell.fixture.world.volume(volume(1), error());
    let opened = super::slot_host::part_tick(cell);
    assert_eq!(reading(cell, &opened).clock_us, Some(0), "{reach:?}");
    with_reach(cell, reach);
    cell.now_us += 10 * S;
    let tick = tick_with_shard_2_unread(cell);
    reading(cell, &tick)
}

#[test]
fn a_clock_a_shared_record_opened_closes_where_the_first_single_reach_survey_reads_an_earlier_state()
 {
    let impaired = (ShardState::VolumeImpaired, Blocker::VolumeImpaired);
    let requested = (
        ShardState::RetirementRequested,
        Blocker::RetirementRequested,
    );
    let unconfirmed = (ShardState::LossUnconfirmed, Blocker::LossUnconfirmed);
    let entries: [(Enters, (ShardState, Blocker), &[bool]); 3] = [
        (enters_impaired, impaired, &[false, true]),
        (enters_requested, requested, &[false]),
        (enters_unconfirmed, unconfirmed, &[false, true]),
    ];
    let reaches = [Reach::Shared, Reach::Instance, Reach::Attached];
    for (enters, (state, blocker), starts) in entries {
        for (reach, first) in reaches
            .into_iter()
            .flat_map(|reach| starts.iter().map(move |first| (reach, *first)))
        {
            let case = format!("{reach:?} {state:?} first attempt {first}");
            let mut cell = Cell::new(HOSTS, 2);
            rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
                attempts: if first { 0 } else { record.attempts },
                ..record
            });
            assert_eq!(cell.shard(1).attempts == 0, first, "{case}");
            let read = enters(&mut cell, reach);
            assert_eq!((read.state, read.blocker), (state, Some(blocker)), "{case}");
            cell.now_us += 10 * S;
            let unread = tick_with_shard_1_unread(&mut cell);
            for (read, elapsed_us) in [(&read, 10 * S), (&unread, 20 * S)] {
                let shown = (read.exposure_us, read.clock_us, read.overdue);
                let open = Some(elapsed_us);
                match reach {
                    Reach::Shared => assert_eq!(shown, (open, open, false), "{case}: {read:?}"),
                    _ => assert_eq!(shown, (None, None, false), "{case}: {read:?}"),
                }
            }
            cell.clean();
        }
    }
}

fn tick_with_shard_1_unread(cell: &mut Cell) -> Reading {
    use crate::storage::store::sim::Arm;
    cell.fixture.store.schedule(Arm::Pass);
    cell.fixture.store.schedule(Arm::Unavailable);
    let tick = super::slot_host::part_tick(cell);
    let read = reading(cell, &tick);
    assert!(
        matches!(read.state, ShardState::Unobserved(_)),
        "the store refused shard 1's record: {read:?}"
    );
    read
}

#[test]
fn a_survey_that_leaves_the_shard_unread_keeps_an_open_clock_counting_and_opens_none() {
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut cell = without_a_candidate();
        let tick = super::slot_host::part_tick(&mut cell);
        assert_eq!(reading(&cell, &tick).clock_us, Some(0), "{reach:?}");
        with_reach(&cell, reach);
        cell.now_us += 10 * S;
        let unread = tick_with_shard_1_unread(&mut cell);
        let open = (unread.exposure_us, unread.clock_us);
        assert_eq!(open, (Some(10 * S), Some(10 * S)), "{reach:?}: {unread:?}");
        cell.now_us += 10 * S;
        let tick = super::slot_host::part_tick(&mut cell);
        let read = reading(&cell, &tick);
        cell.now_us += 10 * S;
        let unread = tick_with_shard_1_unread(&mut cell);
        match reach {
            Reach::Shared => {
                assert_eq!(read.clock_us, Some(20 * S), "{read:?}");
                assert_eq!(unread.clock_us, Some(30 * S), "{unread:?}");
                let slot = |label| STANDBYS.iter().position(|listed| *listed == label);
                let (past, unknown) = (
                    slot(Standby::Past).unwrap(),
                    slot(Standby::Unknown).unwrap(),
                );
                cell.now_us += cell.bounds.config().standby_target_us;
                let unread = tick_with_shard_1_unread(&mut cell);
                assert!(unread.overdue, "{unread:?}");
                let counted = (unread.standby[past], unread.standby[unknown]);
                assert_eq!(counted, (0, 1), "{unread:?}");
                cell.now_us += 10 * S;
                let tick = super::slot_host::part_tick(&mut cell);
                let read = reading(&cell, &tick);
                assert!(read.overdue, "{read:?}");
                let counted = (read.standby[past], read.standby[unknown]);
                assert_eq!(counted, (1, 0), "{read:?}");
            }
            _ => {
                let row = (read.state, read.exposure_us, read.clock_us);
                assert_eq!(row, (ShardState::Protected, None, None), "{reach:?}");
                let closed = (unread.exposure_us, unread.clock_us, unread.overdue);
                assert_eq!(closed, (None, None, false), "{reach:?}: {unread:?}");
            }
        }
        cell.clean();
    }
}

#[test]
fn a_held_restart_gives_a_single_reach_shard_protected_with_restart_held_and_no_clock() {
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut cell = Cell::new(HOSTS, 1);
        with_reach(&cell, reach);
        let read = cell.shard(1);
        let run = crate::host::link::tests::run(7);
        let held = crate::host::agent::tests::held_final(&read, run)
            .entry
            .unwrap();
        let mut seen = Vec::new();
        for _ in 0..30 {
            let entries = [held];
            let publisher = Some((read.owner, &entries[..]));
            let tick = super::slot_host::publishing_tick(&mut cell, publisher);
            if reach != Reach::Shared {
                assert_no_plan(&tick.survey, &format!("{reach:?}"));
            }
            seen.push(reading(&cell, &tick));
            cell.now_us += 10 * S;
        }
        let restart = |read: &Reading| read.blocker == Some(Blocker::RestartHeld);
        let first = seen.iter().position(restart);
        assert!(first.is_some(), "{reach:?}: {seen:?}");
        let held_from = &seen[first.unwrap()..];
        assert!(
            held_from.len() > 10 && held_from.iter().all(restart),
            "{seen:?}"
        );
        let slot = Blocker::RestartHeld.position();
        assert!(
            held_from.iter().all(|read| read.blockers[slot] == 1),
            "{reach:?}: {seen:?}"
        );
        if reach == Reach::Shared {
            let enrolling = |read: &Reading| {
                matches!(read.state, ShardState::Enrolling { .. }) && read.clock_us.is_some()
            };
            assert!(held_from.iter().all(enrolling), "{seen:?}");
        } else {
            let closed = |read: &Reading| {
                let clock = (read.exposure_us, read.clock_us);
                read.state == ShardState::Protected && clock == (None, None)
            };
            assert!(seen.iter().all(closed), "{reach:?}: {seen:?}");
        }
        cell.clean();
    }
}

#[test]
fn the_release_of_an_omitted_single_reach_shards_census_entry_alarms_on_each_turn() {
    use super::actuate::{released, relist};
    use crate::failover::reconcile::ReconcileError;
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut cell = Cell::new(HOSTS, 1);
        with_reach(&cell, reach);
        let planted = stale_slot(&mut cell);
        relist(&mut cell, Vec::clear);
        let before = commits(&cell);
        let mut asked = Vec::new();
        for _ in 0..TICKS {
            let (survey, outcomes) = cell.tick();
            asked.push((survey.plan().holds.warm_up, released(&outcomes)));
        }
        let first = asked.iter().position(|(warming, _)| !warming);
        let first = first.expect("the survey leaves its warm-up");
        assert!(
            asked[..first]
                .iter()
                .all(|(_, verdicts)| verdicts.is_empty()),
            "{asked:?}"
        );
        let turns: Vec<_> = asked[first..]
            .iter()
            .map(|(_, verdicts)| verdicts.clone())
            .collect();
        match reach {
            Reach::Shared => {
                assert_eq!(turns[0], [(1, Verdict::Advance)], "{asked:?}");
                assert!(turns[1..].iter().all(Vec::is_empty), "{asked:?}");
                assert_eq!(census_of(cell.store()).unwrap().slot(id(1)), None);
            }
            _ => {
                let alarm = Verdict::Alarm(Reason::Step(ReconcileError::SingleReach));
                assert!(turns.len() > TICKS / 2, "{reach:?}: {asked:?}");
                assert!(
                    turns.iter().all(|verdicts| *verdicts == [(1, alarm)]),
                    "{reach:?}: {asked:?}"
                );
                let slot = census_of(cell.store()).unwrap().slot(id(1));
                assert_eq!(slot, Some(planted), "{reach:?}");
                assert_no_writes(&cell, &before, &format!("{reach:?}"));
            }
        }
        cell.clean();
    }
}

fn starts_beside(reach: Reach, impaired: bool) -> Vec<u32> {
    use super::survey::{Scene, bounds_with, records, volume_record};
    use crate::storage::store_tests::OWNER;
    let owners = [(1, OWNER), (2, 13), (3, 13), (4, OWNER), (5, OWNER)];
    let shards = owners.map(|(number, owner)| {
        let mut held = records(number, owner, None, volume_record());
        if number > 3 {
            held.record.reach = reach;
            if impaired {
                held.judgement.health = Some(Health::Impaired);
            }
        }
        held
    });
    let scene = Scene::new(shards.to_vec());
    let bounds = bounds_with(|config| config.enroll_inflight_max = 64);
    let plan = scene.plan_under(&bounds);
    for (number, _) in owners {
        let (state, _) = super::survey::state_of(&plan, number);
        let standby = matches!(
            state,
            ShardState::Enrolling {
                need: Need::Standby,
                ..
            }
        );
        match (number > 3, impaired, reach) {
            (true, true, _) => assert_eq!(state, ShardState::VolumeImpaired, "{number}"),
            (true, false, Reach::Instance | Reach::Attached) => {
                assert_eq!(state, ShardState::Protected, "{number}");
            }
            _ => assert!(standby, "{number}: {state:?}"),
        }
    }
    (super::survey::reserves(&plan).iter())
        .map(|(shard, _)| *shard)
        .collect()
}

/// Starts tied on need and exposure order by the owner's count of unprotected shards, which counts `Shared` shards
/// alone.
#[test]
fn the_start_order_counts_an_owners_shared_shards_alone_in_a_zone_of_mixed_reaches() {
    assert_eq!(starts_beside(Reach::Shared, false), [1, 4, 5, 2, 3]);
    assert_eq!(starts_beside(Reach::Shared, true), [1, 2, 3]);
    for reach in [Reach::Instance, Reach::Attached] {
        for impaired in [false, true] {
            let starts = starts_beside(reach, impaired);
            assert_eq!(starts, [2, 3, 1], "{reach:?} impaired {impaired}");
        }
    }
}

fn tick_with_shard_2_unread(cell: &mut Cell) -> Tick {
    cell.faults.borrow_mut().unread = Some(Key::Shard(id(2)));
    let tick = super::slot_host::part_tick(cell);
    cell.faults.borrow_mut().unread = None;
    let neighbor = super::survey::state_of(tick.survey.plan(), 2).0;
    assert!(
        matches!(neighbor, ShardState::Unobserved(_)),
        "the store refused shard 2's record: {neighbor:?}"
    );
    tick
}

#[test]
fn a_single_reach_shards_own_unconfirmed_loss_counts_in_its_slot_and_runs_no_clock_at_the_loop() {
    let slot = Blocker::LossUnconfirmed.position();
    let unconfirmed = (ShardState::LossUnconfirmed, Some(Blocker::LossUnconfirmed));
    let closed = |read: &Reading| (read.exposure_us, read.clock_us, read.overdue);
    for first in [false, true] {
        for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
            let case = format!("{reach:?} first attempt {first}");
            let mut cell = Cell::new(HOSTS, 2);
            rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
                reach,
                attempts: if first { 0 } else { record.attempts },
                ..record
            });
            assert_eq!(cell.shard(1).attempts == 0, first, "{case}");
            cell.fixture.world.volume(volume(1), error());
            let decided = match (reach, first) {
                (Reach::Shared, _) => ShardState::Replacing { phase: Phase::Open },
                (_, true) => ShardState::Initial,
                (_, false) => ShardState::Protected,
            };
            let first_us = cell.now_us;
            let assert_clock = |read: &Reading, now_us: u64, at: &str| {
                let open = Some(now_us - first_us);
                match reach {
                    Reach::Shared => {
                        let shown = (read.exposure_us, read.clock_us);
                        assert_eq!(shown, (open, open), "{case} {at}: {read:?}");
                    }
                    _ => assert_eq!(closed(read), (None, None, false), "{case} {at}: {read:?}"),
                }
            };
            let assert_decided = |read: &Reading, now_us: u64, at: &str| {
                let counts = (read.blockers[slot], read.lost);
                let row = (read.state, read.blocker);
                assert_eq!((row, counts), ((decided, None), (0, 1)), "{case} {at}");
                if reach != Reach::Shared {
                    assert_eq!(read.label, Some(Standby::Unneeded), "{case} {at}");
                }
                assert_clock(read, now_us, at);
            };
            let before = tick_until(&mut cell, decided);
            assert_decided(&before, cell.now_us, "before");
            let mut seen = Vec::new();
            for _ in 0..4 {
                cell.now_us += 10 * S;
                let tick = tick_with_shard_2_unread(&mut cell);
                seen.push((cell.now_us, reading(&cell, &tick)));
            }
            cell.now_us += 10 * S;
            let readable = super::slot_host::part_tick(&mut cell);
            let neighbor = super::survey::state_of(readable.survey.plan(), 2).0;
            let read = !matches!(neighbor, ShardState::Unobserved(_));
            assert!(read, "{case}: the tick read shard 2: {neighbor:?}");
            seen.push((cell.now_us, reading(&cell, &readable)));
            for (at, (now_us, read)) in seen.iter().enumerate() {
                assert_eq!((read.state, read.blocker), unconfirmed, "{case} {at}");
                let counts = (read.blockers[slot], read.lost);
                assert_eq!(counts, (1, 1), "{case} {at}: {read:?}");
                assert_clock(read, *now_us, &format!("{at}"));
                if reach != Reach::Shared {
                    assert_eq!(read.label, Some(Standby::Unneeded), "{case} {at}");
                }
            }
            cell.now_us += 10 * S;
            let tick = super::slot_host::part_tick(&mut cell);
            assert_decided(&reading(&cell, &tick), cell.now_us, "after");
            cell.clean();
        }
    }
}

#[test]
fn a_volume_with_no_status_value_outside_state_error_leaves_a_single_reach_shard_protected_and_uncounted()
 {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let unvalued = condition(ListedVolumeState::InUse, VolumeStatus::InsufficientData);
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut cell = Cell::new(HOSTS, 1);
        with_reach(&cell, reach);
        assert!(cell.shard(1).attempts > 0, "{reach:?}");
        cell.fixture.world.volume(volume(1), unvalued);
        for at in 0..4 {
            let tick = super::slot_host::part_tick(&mut cell);
            let read = reading(&cell, &tick);
            assert_eq!(
                (read.lost, read.unjudged),
                (0, 1),
                "{reach:?} {at}: {read:?}"
            );
            let loss = Blocker::LossUnconfirmed.position();
            let impaired = Blocker::VolumeImpaired.position();
            let slots = (read.blockers[loss], read.blockers[impaired]);
            assert_eq!(slots, (0, 0), "{reach:?} {at}: {read:?}");
            match reach {
                Reach::Shared => {
                    assert_ne!(read.state, ShardState::Protected, "{at}: {read:?}");
                    assert_eq!(read.clock_us, Some(at * 10 * S), "{at}: {read:?}");
                }
                _ => {
                    let row = (read.state, read.blocker, read.label);
                    let protected = (ShardState::Protected, None, Some(Standby::Unneeded));
                    assert_eq!(row, protected, "{reach:?} {at}");
                    let closed = (read.exposure_us, read.clock_us, read.overdue);
                    assert_eq!(closed, (None, None, false), "{reach:?} {at}: {read:?}");
                    assert_no_plan(&tick.survey, &format!("{reach:?} {at}"));
                }
            }
            cell.now_us += 10 * S;
        }
        cell.fixture.world.volume(volume(1), error());
        let decided = match reach {
            Reach::Shared => ShardState::Replacing { phase: Phase::Open },
            _ => ShardState::Protected,
        };
        let valued = tick_until(&mut cell, decided);
        assert_eq!(
            (valued.lost, valued.unjudged),
            (1, 0),
            "{reach:?}: {valued:?}"
        );
        cell.clean();
    }
}

#[test]
fn a_retirement_request_keeps_a_single_reach_shard_in_its_slot_with_no_clock_at_the_loop() {
    let slot = Blocker::RetirementRequested.position();
    let requested = (
        ShardState::RetirementRequested,
        Some(Blocker::RetirementRequested),
    );
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut cell = Cell::new(HOSTS, 1);
        with_reach(&cell, reach);
        let record = cell.shard(1);
        assert!(record.attempts > 0, "{reach:?}");
        let mut entry = super::observe::entry("vol-0a", 1, record.generation.get(), 1);
        entry.volume = volume(1);
        entry.serving = Some(crate::failover::serving::State::Serving);
        entry.flip = true;
        let entries = [entry];
        for at in 0..6 {
            let publisher = Some((record.owner, &entries[..]));
            let tick = super::slot_host::publishing_tick(&mut cell, publisher);
            let read = reading(&cell, &tick);
            assert_eq!((read.state, read.blocker), requested, "{reach:?} {at}");
            assert_eq!(read.blockers[slot], 1, "{reach:?} {at}: {read:?}");
            let elapsed = Some(at * 10 * S);
            match reach {
                Reach::Shared => {
                    let open = (read.exposure_us, read.clock_us);
                    assert_eq!(open, (elapsed, elapsed), "{at}: {read:?}");
                }
                _ => {
                    let closed = (read.exposure_us, read.clock_us, read.overdue);
                    assert_eq!(closed, (None, None, false), "{reach:?} {at}: {read:?}");
                    assert_eq!(read.label, Some(Standby::Unneeded), "{reach:?} {at}");
                    assert_no_plan(&tick.survey, &format!("{reach:?} {at}"));
                }
            }
            cell.now_us += 10 * S;
        }
        cell.clean();
    }
}

#[test]
fn a_single_reach_shard_whose_owner_is_lost_reads_blocked_with_the_loss_unconfirmed_and_takes_no_step()
 {
    use crate::failover::report::Phase as OwnerPhase;
    use crate::failover::report::alarm_tests::{catalog, fired_on_parts};
    use crate::failover::report::status::{Class, ZonePart};
    use crate::failover::serving::State;

    let history = |reach: Reach, silent: bool, lost: bool| {
        let mut cell = Cell::new(HOSTS, 1);
        with_reach(&cell, reach);
        let owner = owner_of(1, HOSTS);
        let other = (1..=HOSTS).rev().find(|number| *number != owner.get());
        let record = cell.shard(1);
        let serving = VolumeEntry {
            serving: Some(State::Serving),
            phase: Some(OwnerPhase::Serving),
            ..super::observe::entry(
                record.active.as_str(),
                1,
                record.generation.get(),
                record.attempts,
            )
        };
        let (mut parts, mut rows, mut steps) = (Vec::new(), Vec::new(), 0);
        for at in 0..60 {
            if silent && at == 5 {
                cell.silent.push(other.unwrap());
            }
            if lost && at == 20 {
                cell.lose(owner.get());
            }
            let tick = super::slot_host::publishing_tick(&mut cell, Some((owner, &[serving])));
            let status = &tick.survey.status().shards;
            let row = status.iter().find(|row| row.shard == id(1)).unwrap();
            rows.push((row.state, row.blocker, tick.classes[0]));
            steps += tick.survey.plan().steps.len();
            cell.now_us += 10 * S;
            parts.push(tick.part);
        }
        cell.clean();
        (parts, rows, steps)
    };
    let fired = |parts: &[ZonePart]| -> BTreeMap<String, usize> {
        let catalog = catalog();
        let rows = catalog["rows"].as_array().unwrap().iter();
        let in_records = |row: &&serde_json::Value| row["window"]["reports"].is_u64();
        let status = rows
            .filter(|row| row["source"] == "status")
            .filter(in_records);
        let ids = status.map(|row| row["id"].as_str().unwrap().to_owned());
        let counted = ids.map(|id| {
            let count = fired_on_parts(&id, parts);
            (id, count)
        });
        counted.filter(|(_, count)| *count > 0).collect()
    };
    let own = |before: &BTreeMap<String, usize>, behind: &BTreeMap<String, usize>| -> Vec<String> {
        let new = behind.keys().filter(|row| !before.contains_key(*row));
        new.cloned().collect()
    };
    let serving = (ShardState::Protected, None, Class::Served);
    let stranded = (NAMED.0, NAMED.1, Class::Blocked);
    for reach in [Reach::Instance, Reach::Attached] {
        let (whole, lost) = (history(reach, false, false), history(reach, false, true));
        assert_eq!(whole.1.last(), Some(&serving), "{reach:?}: {:?}", whole.1);
        assert!(!whole.1.contains(&stranded), "{reach:?}");
        assert_eq!(lost.1.last(), Some(&stranded), "{reach:?}");
        let first = lost.1.iter().position(|row| *row == stranded);
        let window =
            "the report of tick 19 is 40 s old at tick 23, past three report periods of 10 s";
        assert_eq!(first, Some(23), "{reach:?}: {window}");
        let later = lost.1[23..].iter().all(|row| *row == stranded);
        assert!(later, "{reach:?}: {:?}", &lost.1[23..]);
        assert_eq!(lost.2, 0, "{reach:?}: the plan's steps");
        let apart = own(&fired(&whole.0), &fired(&lost.0));
        assert_eq!(apart, ["host-silent", "shard-blocked"], "{reach:?}");

        let (alone, both) = (history(reach, true, false), history(reach, true, true));
        assert_eq!(alone.1.last(), Some(&serving), "{reach:?}");
        assert!(!alone.1.contains(&stranded), "{reach:?}");
        assert_eq!(both.1.last(), Some(&stranded), "{reach:?}");
        let apart = own(&fired(&alone.0), &fired(&both.0));
        assert_eq!(apart, ["shard-blocked"], "{reach:?}");
    }
}

#[test]
fn a_later_loss_behind_a_retained_single_reach_loss_stays_held_until_the_operator_s_release() {
    use super::replace::{peer, receipt};
    use crate::failover::reconcile::OperatorRelease;

    let last = |reach: Reach, release: bool| {
        let mut cell = Cell::new(HOSTS, 2);
        cell.fixture.waiting = true;
        with_reach(&cell, reach);
        let before = cell.shard(2).generation;
        let mut state = None;
        for at in 0..440 {
            if at == 20 {
                cell.fixture.world.volume(volume(1), error());
            }
            if at == 140 {
                let active = cell.shard(2).active;
                cell.fixture.world.volume(active, error());
            }
            if release && at == 260 {
                let held = receipt(&cell, 2).expect("the later loss's receipt");
                assert!(held.held, "{reach:?}");
                let released =
                    peer(&cell).release_hold(&OperatorRelease::diagnosed(), held.request);
                assert!(released.unwrap().value().released, "{reach:?}");
            }
            let (survey, _) = cell.tick();
            let row = survey.plan().shards.iter().find(|plan| plan.shard == id(2));
            state = row.map(|row| row.state);
        }
        cell.clean();
        (state, cell.shard(2).generation > before)
    };
    let replaced = (Some(ShardState::Initial), true);
    assert_eq!(last(Reach::Shared, false), replaced);
    for reach in [Reach::Attached, Reach::Instance] {
        let held = (Some(ShardState::ReplacementHeld), false);
        assert_eq!(last(reach, false), held, "{reach:?}");
        assert_eq!(last(reach, true), replaced, "{reach:?}");
    }
}

#[test]
fn a_single_reach_shard_whose_owner_the_directory_retires_reads_owner_retired_in_the_warm_up_and_outside_it()
 {
    let retired_at = Blocker::OwnerRetired.position();
    let owner = host(owner_host());
    let rows = [
        (1, ShardState::Protected, ShardState::LossUnconfirmed),
        (0, ShardState::Initial, ShardState::LossUnconfirmed),
    ];
    for (reach, away) in [
        (Reach::Instance, false),
        (Reach::Attached, false),
        (Reach::Instance, true),
        (Reach::Attached, true),
    ] {
        for (attempts, warm, settled) in rows {
            let mut cell = cut_off(reach, attempts, (InstanceState::Running, StatusCheck::Ok));
            cell.list(owner, DirectoryState::Retired);
            if away {
                let listing = cell.fixture.listing.as_mut().unwrap();
                let mut listed = listing.hosts.iter_mut();
                let row = listed.find(|row| row.host == owner).unwrap();
                row.placement.zone = crate::failover::standbys::Zone(2);
                cell.restart();
            }
            let mut sides = (0, 0);
            for tick in 0..TICKS {
                let ran = super::slot_host::part_tick(&mut cell);
                cell.actuate(&ran.survey);
                cell.after_actuate();
                let context = format!("{reach:?} away {away} attempts {attempts} tick {tick}");
                let warming = ran.survey.plan().holds.warm_up;
                let state = if warming { warm } else { settled };
                let row = super::survey::state_of(ran.survey.plan(), 1);
                assert_eq!(row, (state, Some(Blocker::OwnerRetired)), "{context}");
                assert_eq!(ran.part.blockers[retired_at], 1, "{context}");
                assert_eq!(ran.part.flags.warm_up, warming, "{context}");
                sides = (sides.0 + u32::from(warming), sides.1 + u32::from(!warming));
            }
            assert!(sides.0 > 0 && sides.1 > 0, "{reach:?}: {sides:?}");
            if away {
                cell.clean();
                continue;
            }
            cell.silent.clear();
            let answering = run(&mut cell).0.pop().unwrap();
            let row = super::survey::state_of(answering.plan(), 1);
            let context = format!("a retired owner that answers, {reach:?} attempts {attempts}");
            assert_eq!(row, (warm, Some(Blocker::OwnerRetired)), "{context}");
            cell.clean();
        }
    }
    let mut cell = cut_off(Reach::Shared, 1, (InstanceState::Running, StatusCheck::Ok));
    cell.list(owner, DirectoryState::Retired);
    for tick in 0..TICKS {
        let ran = super::slot_host::part_tick(&mut cell);
        cell.actuate(&ran.survey);
        cell.after_actuate();
        let row = super::survey::state_of(ran.survey.plan(), 1);
        assert_ne!(row.1, Some(Blocker::OwnerRetired), "shared, tick {tick}");
        assert_eq!(ran.part.blockers[retired_at], 0, "shared, tick {tick}");
    }
}
