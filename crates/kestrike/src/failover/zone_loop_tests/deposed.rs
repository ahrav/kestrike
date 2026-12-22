use crate::failover::poll::Holder;
use crate::failover::records::{Host, ShardRecord};
use crate::failover::report::{Phase, RecordedRole, VolumeEntry};
use crate::failover::retire::Target;
use crate::failover::serving::State;
use crate::failover::sim::host;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::Key;

use super::actuate::{Cell, hosts_of, owner, shard};
use super::directory::instance;
use super::observe::entry;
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
    let status = crate::host::recover::standing((&holder, record.shard, run), &held, &record);
    status
        .entry
        .expect("a standby wait's status holds an entry")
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

fn taken_over(hosts: u64) -> (Cell, Host, VolumeEntry) {
    let mut cell = Cell::new(hosts, 1);
    for _ in 0..40 {
        if cell.shard(1).standby.is_some() {
            break;
        }
        round(&mut cell, &[]);
    }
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
    (cell, deposed, serving(&before))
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
