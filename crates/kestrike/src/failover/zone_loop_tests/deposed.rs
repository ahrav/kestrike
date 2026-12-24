use crate::failover::poll::Holder;
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::records::{Host, ShardRecord};
use crate::failover::report::{Phase, RecordedRole, VolumeEntry};
use crate::failover::retire::Target;
use crate::failover::serving::State;
use crate::failover::sim::host;
use crate::failover::standbys::Population;
use crate::failover::zone_loop::directory::{Color, DirectoryState};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::Key;

use super::actuate::{Cell, hosts_of, owner, reconciler_client, shard};
use super::config::bounds;
use super::directory::instance;
use super::observe::{ZONE, entry};
use super::world::Event;

fn serving(record: &ShardRecord) -> VolumeEntry {
    let (number, generation) = (record.shard.get(), record.generation.get());
    VolumeEntry {
        serving: Some(State::Serving),
        phase: Some(Phase::Serving),
        ..entry(record.active.as_str(), number, generation, record.attempts)
    }
}

fn waiting(cell: &Cell, host: Host) -> VolumeEntry {
    let (record, held) = (cell.shard(1), cell.volume(1));
    let holder = Holder {
        volume: record.active,
        host,
        instance: instance(host.get()),
    };
    let run = crate::host::link::tests::run(7);
    let status =
        crate::host::recover::standing((&holder, record.shard, run), (&held, &record), None);
    let entry = status
        .entry
        .expect("a standby wait's status holds an entry");
    VolumeEntry {
        phase: Some(status.phase),
        ..entry
    }
}

fn round(cell: &mut Cell, others: &[(Host, VolumeEntry)]) -> Survey {
    let record = cell.shard(1);
    let survey = cell.survey_of(|number| {
        let sealed = others.iter().filter(|(host, _)| host.get() == number);
        let sealed: Vec<VolumeEntry> = sealed.map(|(_, entry)| *entry).collect();
        match sealed.is_empty() && number == record.owner.get() {
            true => vec![serving(&record)],
            false => sealed,
        }
    });
    cell.actuate(&survey);
    cell.after_actuate();
    survey
}

/// A cell of `hosts` hosts whose shard 1 names a standby.
fn protected(hosts: u64) -> Cell {
    let mut cell = Cell::new(hosts, 1);
    for _ in 0..40 {
        if cell.shard(1).standby.is_some() {
            break;
        }
        round(&mut cell, &[]);
    }
    cell
}

fn taken_over(hosts: u64) -> (Cell, Host, VolumeEntry) {
    let mut cell = protected(hosts);
    let (deposed, lost) = take_over(&mut cell);
    (cell, deposed, lost)
}

/// The named standby's takeover write of shard 1: the deposed owner and the entry its reports held.
fn take_over(cell: &mut Cell) -> (Host, VolumeEntry) {
    let before = cell.shard(1);
    let (deposed, successor) = (before.owner, before.standby.expect("a named standby"));
    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client
        .take_over(&read, Target::of(read.value()), successor)
        .unwrap();
    assert_eq!(
        (cell.shard(1).owner, cell.shard(1).standby),
        (successor, None)
    );
    (deposed, serving(&before))
}

/// What a deposed owner's last report can hold of its shard other than a standing serving machine: no entry, an
/// entry with no serving state, a withdrawn machine's and a closed one's.
fn shapes(record: &ShardRecord) -> [Vec<VolumeEntry>; 4] {
    let reads = |state| VolumeEntry {
        serving: state,
        phase: None,
        ..serving(record)
    };
    [
        Vec::new(),
        vec![reads(None)],
        vec![reads(Some(State::Withdrawn))],
        vec![reads(Some(State::Closed))],
    ]
}

/// One round in which `host` seals `sealed` and every other host a report with no entry.
fn seal(cell: &mut Cell, host: Host, sealed: &[VolumeEntry]) -> Survey {
    let survey = cell.survey_of(|number| match number == host.get() {
        true => sealed.to_vec(),
        false => Vec::new(),
    });
    cell.actuate(&survey);
    cell.after_actuate();
    survey
}

/// Shard 1's owner seals `last`, which the loop accepts, and the named standby then takes the shard over: the
/// deposed owner's last report is older than the takeover.
fn deposed_behind(hosts: u64, shape: usize) -> (Cell, Host, Vec<VolumeEntry>) {
    let mut cell = protected(hosts);
    let record = cell.shard(1);
    let last = shapes(&record)[shape].clone();
    let survey = seal(&mut cell, record.owner, &last);
    assert_eq!(verdict(&survey, record.owner), HostEvidence::Live);
    assert_eq!(survey.plan().shards[0].state, ShardState::Protected);
    let (deposed, _) = take_over(&mut cell);
    (cell, deposed, last)
}

fn names(step: &Step, named: Host) -> bool {
    matches!(
        *step,
        Step::Reserve { host, .. }
            | Step::RecordAttach { host, .. }
            | Step::Attach { host, .. }
            | Step::Designate { host, .. }
        if host == named
    )
}

fn verdict(survey: &Survey, host: Host) -> HostEvidence {
    let zone = survey.observation().zone.as_ref().unwrap();
    let view = zone.hosts.iter().find(|view| view.entry.host == host);
    view.unwrap().verdict
}

#[test]
fn a_reserved_deposed_owner_is_designated_only_once_its_report_shows_no_standing_machine() {
    let (mut cell, deposed, lost) = taken_over(2);
    let withdrawn = VolumeEntry {
        serving: Some(State::Withdrawn),
        phase: Some(Phase::Withdrawn),
        ..lost
    };
    let first = round(&mut cell, &[(deposed, withdrawn)]);
    let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == deposed);
    assert!(
        first.plan().steps.iter().any(reserves),
        "{:?}",
        first.plan()
    );
    for state in [State::PreBoundary, State::Recovering, State::Serving] {
        let stands = VolumeEntry {
            serving: Some(state),
            ..lost
        };
        let survey = round(&mut cell, &[(deposed, stands)]);
        assert_eq!(verdict(&survey, deposed), HostEvidence::Live);
        let plan = survey.plan();
        assert!(
            !plan.steps.iter().any(|step| names(step, deposed)),
            "{state:?}: {:?}",
            plan.steps
        );
        let held = plan.shards[0];
        assert!(
            matches!(held.state, ShardState::Enrolling { host, .. } if host == deposed),
            "{state:?}: {:?}",
            held.state
        );
        assert_eq!(held.blocker, Some(Blocker::NoEligibleHost), "{state:?}");
        assert_eq!(cell.shard(1).standby, None, "{state:?}");
    }
    let waits = waiting(&cell, deposed);
    round(&mut cell, &[(deposed, waits)]);
    assert_eq!(cell.shard(1).standby, Some(deposed));
    cell.clean();
}

#[test]
fn a_deposed_owner_whose_machine_serves_stays_excluded_on_an_entry_the_codec_refuses() {
    use crate::failover::report::{ClockClass, ReportError};
    use crate::host::agent::tests::first_report;
    use crate::host::link::Status;
    use crate::storage::LoadRefusal;
    let (mut cell, deposed, lost) = taken_over(2);
    let sealed_for = |state: State, phase: Phase| {
        let unpaired = VolumeEntry {
            serving: Some(state),
            load_refusal: Some(LoadRefusal::Unrestorable),
            clock_class: Some(ClockClass::Other),
            ..lost
        };
        assert_eq!(unpaired.encode(), Err(ReportError::Flag));
        let run = crate::host::link::tests::run(7);
        let status = Status {
            tenure: unpaired.tenure,
            entry: Some(unpaired),
            ..Status::idle(unpaired.shard, unpaired.volume, run, phase)
        };
        let entries = first_report(&[], &[status]).entries;
        entries.into_iter().map(|entry| (deposed, entry))
    };
    let serving: Vec<(Host, VolumeEntry)> = sealed_for(State::Serving, Phase::Serving).collect();
    let survey = round(&mut cell, &serving);
    assert_eq!(verdict(&survey, deposed), HostEvidence::Live);
    let plan = survey.plan();
    assert!(
        !plan.steps.iter().any(|step| names(step, deposed)),
        "{:?}",
        plan.steps
    );
    assert_eq!(
        (plan.shards[0].state, plan.shards[0].blocker),
        (ShardState::NoCandidate, Some(Blocker::NoEligibleHost))
    );
    let withdrawn: Vec<(Host, VolumeEntry)> =
        sealed_for(State::Withdrawn, Phase::Withdrawn).collect();
    let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == deposed);
    let freed = round(&mut cell, &withdrawn);
    assert!(
        freed.plan().steps.iter().any(reserves),
        "{:?}",
        freed.plan()
    );
    cell.clean();
}

#[test]
fn a_fixed_deposed_owner_is_reserved_again_only_once_its_report_shows_no_standing_machine() {
    for hosts in [2, 6] {
        let (mut cell, deposed, lost) = taken_over(hosts);
        let withdrawn = VolumeEntry {
            serving: Some(State::Withdrawn),
            phase: Some(Phase::Withdrawn),
            ..lost
        };
        let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == deposed);
        let first = round(&mut cell, &[(deposed, withdrawn)]);
        assert!(
            first.plan().steps.iter().any(reserves),
            "{hosts} hosts: {:?}",
            first.plan()
        );
        let mut client = owner(cell.store());
        let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        client.bump(&read).unwrap();
        for _ in 0..2 {
            let survey = round(&mut cell, &[(deposed, lost)]);
            assert_eq!(verdict(&survey, deposed), HostEvidence::Live);
            let plan = survey.plan();
            let held = plan.shards[0];
            assert_eq!(
                (held.state, held.blocker),
                (ShardState::NoCandidate, Some(Blocker::NoEligibleHost)),
                "{hosts} hosts"
            );
            let reserved = |step: &Step| matches!(step, Step::Reserve { .. });
            assert!(
                !plan
                    .steps
                    .iter()
                    .any(|step| names(step, deposed) || reserved(step)),
                "{hosts} hosts: {:?}",
                plan.steps
            );
        }
        let waits = waiting(&cell, deposed);
        let again = round(&mut cell, &[(deposed, waits)]);
        assert!(
            again.plan().steps.iter().any(reserves),
            "{hosts} hosts: {:?}",
            again.plan()
        );
        cell.clean();
    }
}

#[test]
fn a_deposed_owner_is_named_standby_again_only_once_its_report_shows_its_tenure_withdrawn() {
    let (mut cell, deposed, _) = taken_over(6);
    cell.silent.push(deposed.get());
    let record = cell.shard(1);
    let (generation, attempts) = (record.generation.get(), record.attempts);
    let serves = |listed: VolumeEntry| VolumeEntry {
        serving: Some(State::Serving),
        phase: Some(Phase::Serving),
        ..listed
    };
    let elsewhere = [
        serves(entry("vol-0a", 1, generation, attempts)),
        serves(entry(record.active.as_str(), 2, generation, attempts)),
    ];
    let bystanders = (1..=6)
        .map(host)
        .filter(|&host| host != deposed && host != record.owner);
    let others: Vec<(Host, VolumeEntry)> = bystanders
        .flat_map(|host| elsewhere.map(|entry| (host, entry)))
        .collect();
    let mut enrolling = Vec::new();
    let mut named = None;
    for tick in 1..=6 {
        let survey = round(&mut cell, &others);
        if tick == 1 {
            assert_eq!(verdict(&survey, deposed), HostEvidence::Live);
        }
        let steps = survey.plan().steps.iter();
        enrolling.extend(steps.filter(|step| names(step, deposed)).copied());
        let standby = cell.shard(1).standby;
        assert_ne!(
            standby,
            Some(deposed),
            "tick {tick} behind the takeover names the deposed host, which read {:?} on it",
            verdict(&survey, deposed)
        );
        if let Some(standby) = standby {
            named = Some(standby);
            break;
        }
    }
    let named = named.expect("a standby within six ticks of the takeover");
    assert!(enrolling.is_empty(), "{enrolling:?}");
    assert!(!cell.silent.contains(&named.get()));
    let survey = round(&mut cell, &others);
    assert_eq!(verdict(&survey, named), HostEvidence::Live);
    assert_eq!(survey.plan().shards[0].state, ShardState::Protected);
    assert_eq!(cell.shard(1).standby, Some(named));
    cell.clean();

    let (mut cell, deposed, lost) = taken_over(2);
    let entries = hosts_of(&cell.volume(1));
    let calls = cell.fixture.world.events().len();
    assert_eq!(lost.serving, Some(State::Serving));
    for _ in 0..3 {
        let survey = round(&mut cell, &[(deposed, lost)]);
        assert_eq!(verdict(&survey, deposed), HostEvidence::Live);
        let plan = survey.plan();
        let held = plan.shards[0];
        assert_eq!(
            (held.state, held.blocker),
            (ShardState::NoCandidate, Some(Blocker::NoEligibleHost))
        );
        assert!(
            !plan.steps.iter().any(|step| names(step, deposed)),
            "{:?}",
            plan.steps
        );
        assert_eq!(cell.shard(1).standby, None);
    }
    let withdrawn = VolumeEntry {
        serving: Some(State::Withdrawn),
        phase: Some(Phase::Withdrawn),
        ..lost
    };
    assert_eq!(withdrawn.role, Some(RecordedRole::Owner));
    let first = round(&mut cell, &[(deposed, withdrawn)]);
    let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == deposed);
    assert!(
        first.plan().steps.iter().any(reserves),
        "{:?}",
        first.plan()
    );
    let waits = waiting(&cell, deposed);
    assert_eq!(
        (waits.role, waits.serving),
        (Some(RecordedRole::Standby), None)
    );
    round(&mut cell, &[(deposed, waits)]);
    assert_eq!(cell.shard(1).standby, Some(deposed));
    assert_eq!(hosts_of(&cell.volume(1)), entries);
    let attached = cell.fixture.world.events()[calls..]
        .iter()
        .any(|event| matches!(event, Event::Attach(..) | Event::Detach(..)));
    assert!(!attached);
    cell.clean();
}

/// The deposed owner's last report is older than the takeover, holds no standing machine of the shard, and the
/// host then stops with its instance listed running. The loop reads it live for the fresh window. A planner that
/// reads that report as the host's word on the tenure it lost reserves the host on the first tick behind the
/// takeover and names it on the second, for each of the four shapes.
#[test]
fn a_deposed_owner_whose_last_report_is_older_than_the_takeover_is_not_named_standby() {
    let cells = [6, 2]
        .into_iter()
        .flat_map(|hosts| (0..4).map(move |shape| (hosts, shape)));
    for (hosts, shape) in cells {
        let (mut cell, deposed, _) = deposed_behind(hosts, shape);
        cell.silent.push(deposed.get());
        for tick in 1..=7 {
            let survey = round(&mut cell, &[]);
            if tick <= 2 {
                assert_eq!(
                    verdict(&survey, deposed),
                    HostEvidence::Live,
                    "{hosts} hosts, {shape}"
                );
            }
            let plan = survey.plan();
            assert!(
                !plan.steps.iter().any(|step| names(step, deposed)),
                "{hosts} hosts, shape {shape}, tick {tick}: {:?}",
                plan.steps
            );
            assert_ne!(
                cell.shard(1).standby,
                Some(deposed),
                "{hosts} hosts, {shape}, tick {tick}"
            );
            if hosts == 2 {
                let held = plan.shards[0];
                assert_eq!(
                    (held.state, held.blocker),
                    (ShardState::NoCandidate, Some(Blocker::NoEligibleHost)),
                    "shape {shape}, tick {tick}"
                );
            }
            if cell.shard(1).standby.is_some() {
                break;
            }
        }
        assert_eq!(
            cell.shard(1).standby.is_some(),
            hosts == 6,
            "{hosts} hosts, shape {shape}"
        );
        cell.clean();
    }
}

/// The host of the case above in a zone of two hosts, with one report more: it seals a report of the same shape
/// behind the takeover, which the loop accepts in the first survey that reads the new record, and then stops.
/// The plan reserves it on that survey and names it on the next, on its kept attach. A planner that counts a
/// report only where it advanced later than that survey never reserves the host.
#[test]
fn a_deposed_owner_is_named_standby_on_one_report_behind_the_takeover() {
    for shape in 0..4 {
        let (mut cell, deposed, last) = deposed_behind(2, shape);
        let entries = hosts_of(&cell.volume(1));
        let calls = cell.fixture.world.events().len();
        let sealed: Vec<(Host, VolumeEntry)> = last.iter().map(|entry| (deposed, *entry)).collect();
        let first = round(&mut cell, &sealed);
        let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == deposed);
        assert!(
            first.plan().steps.iter().any(reserves),
            "{shape}: {:?}",
            first.plan()
        );
        cell.silent.push(deposed.get());
        round(&mut cell, &[]);
        assert_eq!(cell.shard(1).standby, Some(deposed), "{shape}");
        assert_eq!(hosts_of(&cell.volume(1)), entries, "{shape}");
        let attached = cell.fixture.world.events()[calls..]
            .iter()
            .any(|event| matches!(event, Event::Attach(..) | Event::Detach(..)));
        assert!(!attached, "{shape}");
        cell.clean();
    }
}

/// Another writer's reservation names the deposed owner at the record's target while the host's last report is
/// older than the takeover. A planner that dates a new reservation alone designates the entry's host on the
/// next tick.
#[test]
fn a_reserved_deposed_owner_takes_no_step_on_a_report_older_than_the_takeover() {
    let (mut cell, deposed, _) = deposed_behind(2, 2);
    cell.silent.push(deposed.get());
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let report = crate::failover::standbys::tests::roomy(deposed);
    let population = Population { cap: 8 };
    let zone = bounds();
    let target = crate::storage::store_tests::target_now(cell.store(), shard(1));
    let slot = other.reserve(
        &gate,
        &population,
        zone.bounds(),
        ZONE,
        shard(1),
        target,
        &report,
        |_| None,
        |_| false,
    );
    assert_eq!(slot.unwrap().host(), deposed);
    for _ in 0..2 {
        let survey = round(&mut cell, &[]);
        assert_eq!(verdict(&survey, deposed), HostEvidence::Live);
        let plan = survey.plan();
        assert!(
            !plan.steps.iter().any(|step| names(step, deposed)),
            "{:?}",
            plan.steps
        );
        let held = plan.shards[0];
        assert!(
            matches!(held.state, ShardState::Enrolling { host, .. } if host == deposed),
            "{:?}",
            held.state
        );
        assert_eq!(held.blocker, Some(Blocker::NoEligibleHost));
        assert_eq!(cell.shard(1).standby, None);
    }
    cell.clean();
}

#[test]
fn a_deposed_owner_is_not_named_where_the_exposure_clock_stood_open_at_the_takeover() {
    let cells = [6, 2]
        .into_iter()
        .flat_map(|hosts| (0..4).map(move |shape| (hosts, shape)));
    for (hosts, shape) in cells {
        let mut cell = protected(hosts);
        let record = cell.shard(1);
        let last = shapes(&record)[shape].clone();
        cell.fixture.world.faults.instances = true;
        let survey = seal(&mut cell, record.owner, &last);
        let standby = record.standby.expect("a named standby");
        assert_eq!(
            verdict(&survey, standby),
            HostEvidence::Unknown,
            "{hosts} hosts, {shape}"
        );
        cell.fixture.world.faults.instances = false;
        let (deposed, _) = take_over(&mut cell);
        cell.silent.push(deposed.get());
        for tick in 1..=3 {
            let survey = round(&mut cell, &[]);
            if tick == 1 {
                assert_eq!(
                    verdict(&survey, deposed),
                    HostEvidence::Live,
                    "{hosts} hosts, {shape}"
                );
            }
            let steps = &survey.plan().steps;
            assert!(
                !steps.iter().any(|step| names(step, deposed)),
                "{hosts} hosts, shape {shape}, tick {tick}: {steps:?}"
            );
            assert_ne!(
                cell.shard(1).standby,
                Some(deposed),
                "{hosts} hosts, {shape}, tick {tick}"
            );
        }
        if hosts == 2 {
            cell.silent.clear();
            let waits = waiting(&cell, deposed);
            let next = round(&mut cell, &[(deposed, waits)]);
            let reserves =
                |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == deposed);
            assert!(
                next.plan().steps.iter().any(reserves),
                "shape {shape}: {:?}",
                next.plan()
            );
        }
        cell.clean();
    }
}

#[test]
fn a_deposed_owner_whose_last_report_the_loop_first_reads_behind_the_takeover_is_not_named_standby()
{
    for shape in 0..4 {
        let mut cell = protected(2);
        let record = cell.shard(1);
        let last = shapes(&record)[shape].clone();
        cell.fixture.world.faults.reports.insert(record.owner);
        seal(&mut cell, record.owner, &last);
        let (deposed, _) = take_over(&mut cell);
        cell.silent.push(deposed.get());
        for tick in 1..=5 {
            if tick == 3 {
                cell.fixture.world.faults.reports.clear();
            }
            let survey = round(&mut cell, &[]);
            if tick == 3 {
                assert_eq!(verdict(&survey, deposed), HostEvidence::Live, "{shape}");
            }
            let steps = &survey.plan().steps;
            assert!(
                !steps.iter().any(|step| names(step, deposed)),
                "shape {shape}, tick {tick}: {steps:?}"
            );
            assert_eq!(cell.shard(1).standby, None, "{shape}, tick {tick}");
        }
        cell.silent.clear();
        let waits = waiting(&cell, deposed);
        let again = round(&mut cell, &[(deposed, waits)]);
        let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == deposed);
        assert!(
            again.plan().steps.iter().any(reserves),
            "{shape}: {:?}",
            again.plan()
        );
        cell.clean();
    }
}

#[test]
fn a_healthy_attached_host_takes_the_slot_ahead_of_a_deposed_owner_whose_last_report_the_loop_reads_late()
 {
    let mut cell = Cell::new(3, 1);
    let listing = cell.fixture.listing.as_mut().expect("a listing");
    listing.hosts[2].placement.color = Color(2);
    let enroll = |cell: &mut Cell, sealed: &[(Host, VolumeEntry)]| {
        for _ in 0..40 {
            if cell.shard(1).standby.is_some() {
                break;
            }
            round(cell, sealed);
        }
    };
    enroll(&mut cell, &[]);
    let (third, lost) = take_over(&mut cell);
    enroll(&mut cell, &[(third, lost)]);
    let record = cell.shard(1);
    assert!(record.standby.is_some_and(|standby| standby != third));
    assert!(cell.volume(1).enrolled(third).is_some());
    let waits = waiting(&cell, third);
    let last = shapes(&record)[2][0];
    cell.fixture.world.faults.reports.insert(record.owner);
    round(&mut cell, &[(third, waits), (record.owner, last)]);
    let (dead, _) = take_over(&mut cell);
    cell.silent.extend([dead.get(), third.get()]);
    let named =
        |survey: &Survey, host: Host| survey.plan().steps.iter().any(|step| names(step, host));
    let opening = round(&mut cell, &[]);
    assert!(
        !named(&opening, dead) && !named(&opening, third),
        "{:?}",
        opening.plan().steps
    );
    cell.fixture.world.faults.reports.clear();
    let late = round(&mut cell, &[]);
    assert_eq!(verdict(&late, dead), HostEvidence::Live);
    assert!(
        !named(&late, dead) && !named(&late, third),
        "{:?}",
        late.plan().steps
    );
    cell.silent.retain(|&number| number != third.get());
    let waits = waiting(&cell, third);
    let next = round(&mut cell, &[(third, waits)]);
    let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == third);
    assert!(next.plan().steps.iter().any(reserves), "{:?}", next.plan());
    assert!(!named(&next, dead), "{:?}", next.plan().steps);
    let last = round(&mut cell, &[(third, waits)]);
    assert!(!named(&last, dead), "{:?}", last.plan().steps);
    assert_eq!(cell.shard(1).standby, Some(third));
    cell.clean();
}

#[test]
fn a_former_owner_whose_report_source_failed_on_the_opening_survey_is_a_candidate_one_report_later()
{
    let mut cell = protected(2);
    let closed = round(&mut cell, &[]);
    assert_eq!(closed.plan().shards[0].state, ShardState::Protected);
    let (deposed, _) = take_over(&mut cell);
    let waits = waiting(&cell, deposed);
    let named = |survey: &Survey| survey.plan().steps.iter().any(|step| names(step, deposed));
    cell.fixture.world.faults.reports.insert(deposed);
    let opening = round(&mut cell, &[(deposed, waits)]);
    assert!(!named(&opening), "{:?}", opening.plan().steps);
    cell.fixture.world.faults.reports.clear();
    let first = round(&mut cell, &[(deposed, waits)]);
    assert_eq!(verdict(&first, deposed), HostEvidence::Live);
    assert!(!named(&first), "{:?}", first.plan().steps);
    let second = round(&mut cell, &[(deposed, waits)]);
    let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == deposed);
    assert!(
        second.plan().steps.iter().any(reserves),
        "{:?}",
        second.plan()
    );
    round(&mut cell, &[(deposed, waits)]);
    assert_eq!(cell.shard(1).standby, Some(deposed));
    cell.clean();
}

#[test]
fn a_former_owner_whose_held_report_the_opening_survey_reads_again_is_a_candidate_on_its_next_report()
 {
    let mut cell = protected(2);
    let closed = round(&mut cell, &[]);
    assert_eq!(closed.plan().shards[0].state, ShardState::Protected);
    let (deposed, _) = take_over(&mut cell);
    cell.silent.push(deposed.get());
    let opening = round(&mut cell, &[]);
    let steps = &opening.plan().steps;
    assert!(!steps.iter().any(|step| names(step, deposed)), "{steps:?}");
    cell.silent.clear();
    let waits = waiting(&cell, deposed);
    let next = round(&mut cell, &[(deposed, waits)]);
    let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == deposed);
    assert!(next.plan().steps.iter().any(reserves), "{:?}", next.plan());
    cell.clean();
}

#[test]
fn a_reserved_host_that_stops_ahead_of_its_attach_request_is_ended_by_the_stuck_clock() {
    let retire = |cell: &mut Cell, host: Host| {
        let mut listing = cell.fixture.listing.clone().unwrap();
        listing.version += 1;
        let at = listing.hosts.iter().position(|entry| entry.host == host);
        listing.hosts[at.unwrap()].state = DirectoryState::Retired;
        cell.fixture.listing = Some(listing);
    };
    let scene = || {
        let mut cell = protected(7);
        let closed = round(&mut cell, &[]);
        assert_eq!(closed.plan().shards[0].state, ShardState::Protected);
        cell
    };
    let reserved = |survey: &Survey| {
        survey.plan().steps.iter().find_map(|step| match *step {
            Step::Reserve { host, .. } => Some(host),
            _ => None,
        })
    };
    let mut probe = scene();
    let standby = probe.shard(1).standby.expect("a named standby");
    retire(&mut probe, standby);
    let stopped = reserved(&round(&mut probe, &[])).expect("a reservation behind the retirement");
    let mut cell = scene();
    retire(&mut cell, standby);
    cell.silent.push(stopped.get());
    cell.unenrolled.push(stopped.get());
    let (shard, host, target) = (shard(1), stopped, Target::of(&cell.shard(1)));
    let mut history = Vec::new();
    let mut protected = None;
    for tick in 1..=39 {
        let survey = round(&mut cell, &[]);
        let plan = survey.plan();
        let ends = |step: &Step| matches!(*step, Step::End { host, .. } if host == stopped);
        let own = plan
            .steps
            .iter()
            .filter(|step| names(step, stopped) || ends(step));
        history.extend(own.map(|step| (tick, *step)));
        if plan.shards[0].state == ShardState::Protected {
            protected.get_or_insert(tick);
        }
    }
    let expected = [
        (
            1,
            Step::Reserve {
                shard,
                host,
                target,
            },
        ),
        (
            2,
            Step::RecordAttach {
                shard,
                host,
                target,
            },
        ),
        (
            3,
            Step::Attach {
                shard,
                host,
                target,
            },
        ),
        (34, Step::End { shard, host }),
    ];
    assert_eq!(history, expected);
    assert_eq!(protected, Some(39));
    let named = cell.shard(1).standby;
    assert!(
        named.is_some_and(|named| named != stopped && named != standby),
        "{named:?}"
    );
    cell.clean();
}

#[test]
fn a_deposed_owner_is_dated_against_the_first_survey_that_reads_the_new_owner() {
    let cells = [6, 2]
        .into_iter()
        .flat_map(|hosts| (0..4).map(move |shape| (hosts, shape)));
    for (hosts, shape) in cells {
        let mut cell = Cell::new(hosts, 1);
        let record = cell.shard(1);
        let last = shapes(&record)[shape].clone();
        let mut read = None;
        for _ in 0..40 {
            if cell.shard(1).standby.is_some() {
                break;
            }
            read = Some(seal(&mut cell, record.owner, &last));
        }
        let read = read.expect("a round that designates");
        assert_ne!(
            read.plan().shards[0].state,
            ShardState::Protected,
            "{hosts} hosts, {shape}"
        );
        let (deposed, _) = take_over(&mut cell);
        cell.silent.push(deposed.get());
        for tick in 1..=3 {
            let survey = round(&mut cell, &[]);
            if tick == 1 {
                assert_eq!(
                    verdict(&survey, deposed),
                    HostEvidence::Live,
                    "{hosts} hosts, {shape}"
                );
            }
            let steps = &survey.plan().steps;
            assert!(
                !steps.iter().any(|step| names(step, deposed)),
                "{hosts} hosts, shape {shape}, tick {tick}: {steps:?}"
            );
            assert_ne!(
                cell.shard(1).standby,
                Some(deposed),
                "{hosts} hosts, {shape}, tick {tick}"
            );
        }
        if hosts == 2 {
            cell.silent.clear();
            let waits = waiting(&cell, deposed);
            let next = round(&mut cell, &[(deposed, waits)]);
            let reserves =
                |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == deposed);
            assert!(
                next.plan().steps.iter().any(reserves),
                "shape {shape}: {:?}",
                next.plan()
            );
        }
        cell.clean();
    }
}

#[test]
fn a_host_whose_tenure_began_and_ended_between_two_surveys_is_dated_against_the_tenure_behind_it() {
    let mut cell = Cell::new(2, 1);
    let mut read = None;
    for _ in 0..40 {
        if cell.shard(1).standby.is_some() {
            break;
        }
        read = Some(round(&mut cell, &[]));
    }
    let read = read.expect("a round that designates");
    assert_ne!(read.plan().shards[0].state, ShardState::Protected);
    let (first, _) = take_over(&mut cell);
    let mut writer = reconciler_client(cell.store());
    let record = writer.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    writer
        .designate(&record, Target::of(record.value()), first)
        .unwrap();
    let (deposed, _) = take_over(&mut cell);
    assert_eq!(cell.shard(1).owner, first);
    assert_ne!(deposed, first);
    assert_eq!(verdict(&read, deposed), HostEvidence::Live);
    cell.silent.push(deposed.get());
    for tick in 1..=3 {
        let survey = round(&mut cell, &[]);
        let steps = &survey.plan().steps;
        assert!(
            !steps.iter().any(|step| names(step, deposed)),
            "tick {tick}: {steps:?}"
        );
        assert_eq!(cell.shard(1).standby, None, "tick {tick}");
    }
    cell.clean();
}
