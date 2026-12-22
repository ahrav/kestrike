use crate::failover::poll::Holder;
use crate::failover::records::{Host, ShardRecord};
use crate::failover::report::{Members, Phase, RecordedRole, VolumeEntry};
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

/// The named standby's takeover write of shard 1: the deposed owner and the entry its last report held.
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

/// The gauge host `host`'s agent seals from now on: `used` of its owned roles with no fresh entry of their owner
/// process.
fn producers(cell: &mut Cell, host: Host, used: u64) {
    let gauge = Members::Known { used, limit: 1 };
    cell.fixture.producers.insert(host.get(), gauge);
}

/// Shard 1's owner process stops sealing its status: its host's agent seals one report with no entry of the
/// shard that counts the missing producer. Where the agent `restarted`, it seals under a new boot, and ahead of
/// that report one whose gauge reads unavailable, as ahead of its first sync. Then the named standby takes the
/// shard over, and the deposed host's agent, which has synced the new record, counts none.
fn stopped_sealing(hosts: u64, restarted: bool) -> (Cell, Host) {
    let mut cell = protected(hosts);
    let record = cell.shard(1);
    let owner = record.owner;
    let gauges: &[Option<u64>] = match restarted {
        true => &[None, Some(1)],
        false => &[Some(1)],
    };
    if restarted {
        cell.fixture.reboot(owner.get());
    }
    for &gauge in gauges {
        if let Some(used) = gauge {
            producers(&mut cell, owner, used);
        }
        let survey = cell.survey_of(|_| Vec::new());
        assert_eq!(verdict(&survey, owner), HostEvidence::Live);
        cell.actuate(&survey);
        cell.after_actuate();
    }
    let (deposed, _) = take_over(&mut cell);
    assert_eq!(deposed, owner);
    producers(&mut cell, deposed, 0);
    (cell, deposed)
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
    let (mut cell, deposed, lost) = taken_over(2);
    let withdrawn = VolumeEntry {
        serving: Some(State::Withdrawn),
        phase: Some(Phase::Withdrawn),
        ..lost
    };
    let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == deposed);
    let first = round(&mut cell, &[(deposed, withdrawn)]);
    assert!(
        first.plan().steps.iter().any(reserves),
        "{:?}",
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
            (ShardState::NoCandidate, Some(Blocker::NoEligibleHost))
        );
        assert!(
            !plan.steps.iter().any(|step| names(step, deposed)),
            "{:?}",
            plan.steps
        );
    }
    let waits = waiting(&cell, deposed);
    let again = round(&mut cell, &[(deposed, waits)]);
    assert!(
        again.plan().steps.iter().any(reserves),
        "{:?}",
        again.plan()
    );
    cell.clean();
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

/// The owner's process stops sealing its status past the restart grace and its standby takes the shard over. The
/// deposed host's agent runs on: its reports read the host live, hold no entry of the shard and, behind its sync
/// of the new record, count no missing producer. A planner that reads the missing entry as a withdrawn tenure
/// reserves the host on the first tick behind the takeover and names it on the second.
#[test]
fn a_deposed_owner_whose_process_stopped_sealing_is_not_named_standby_on_reports_that_omit_its_entry()
 {
    let (mut cell, deposed) = stopped_sealing(6, false);
    let mut enrolling = Vec::new();
    let mut named = None;
    for tick in 1..=7 {
        let survey = round(&mut cell, &[]);
        assert_eq!(verdict(&survey, deposed), HostEvidence::Live);
        let steps = survey.plan().steps.iter();
        enrolling.extend(steps.filter(|step| names(step, deposed)).copied());
        let standby = cell.shard(1).standby;
        assert_ne!(standby, Some(deposed), "tick {tick} names the deposed host");
        if let Some(standby) = standby {
            named = Some(standby);
            break;
        }
    }
    assert!(enrolling.is_empty(), "{enrolling:?}");
    assert!(
        named.is_some(),
        "a standby within seven ticks of the takeover"
    );
    cell.clean();
}

/// The owner's process stops sealing and its host's agent restarts. The new agent seals under a new boot, first
/// with a gauge that reads unavailable and then, behind its first sync, with the missing producer counted. A
/// planner that judges that second report against the empty report ahead of it alone keeps no reading and names
/// the host.
#[test]
fn a_deposed_owner_whose_agent_restarted_beside_its_stopped_process_is_not_named_standby() {
    let (mut cell, deposed) = stopped_sealing(6, true);
    for tick in 1..=7 {
        let survey = round(&mut cell, &[]);
        assert_eq!(verdict(&survey, deposed), HostEvidence::Live);
        assert!(
            !survey.plan().steps.iter().any(|step| names(step, deposed)),
            "tick {tick}: {:?}",
            survey.plan().steps
        );
        if cell.shard(1).standby.is_some() {
            break;
        }
    }
    let standby = cell.shard(1).standby.expect("a standby within seven ticks");
    assert_ne!(standby, deposed);
    cell.clean();
}

/// The host of the case above in a zone of two hosts, where it is the one host the placement admits: the shard
/// names no standby while the host's reports omit the shard, and the plan reserves and names the host, on its
/// kept attach, from the first report that holds the entry of its next process's standby wait. A planner that
/// keeps its reading past that entry never names the host.
#[test]
fn a_deposed_owner_whose_process_stopped_sealing_is_named_standby_once_its_wait_entry_stands() {
    let (mut cell, deposed) = stopped_sealing(2, false);
    let entries = hosts_of(&cell.volume(1));
    let calls = cell.fixture.world.events().len();
    for _ in 0..3 {
        let survey = round(&mut cell, &[]);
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
    let waits = waiting(&cell, deposed);
    assert_eq!(waits.serving, None);
    let first = round(&mut cell, &[(deposed, waits)]);
    let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == deposed);
    assert!(
        first.plan().steps.iter().any(reserves),
        "{:?}",
        first.plan()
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

/// A planned handoff's outgoing owner: its process ends at once on its transfer, so the report its agent seals
/// next holds no entry of the shard, and the agent, which has synced the record that names the new owner, counts
/// no missing producer. The plan reserves the host on the first tick and names it on the second, on its kept
/// attach. A planner that keeps a reading for every entry that leaves a host's reports gives the shard no standby
/// here, and with another host in the zone gives the standby to that host on a new attach.
#[test]
fn a_handoffs_outgoing_owner_whose_report_omits_its_entry_is_named_standby_at_once_on_its_kept_attach()
 {
    let (mut cell, outgoing, last) = taken_over(2);
    assert_eq!(last.serving, Some(State::Serving));
    producers(&mut cell, outgoing, 0);
    let entries = hosts_of(&cell.volume(1));
    let calls = cell.fixture.world.events().len();
    let first = round(&mut cell, &[]);
    assert_eq!(verdict(&first, outgoing), HostEvidence::Live);
    let zone = first.observation().zone.as_ref().unwrap();
    let view = zone.hosts.iter().find(|view| view.entry.host == outgoing);
    let report = view.unwrap().report.as_ref().unwrap();
    assert!(report.entries.is_empty(), "{:?}", report.entries);
    let reserves = |step: &Step| matches!(*step, Step::Reserve { host, .. } if host == outgoing);
    assert!(
        first.plan().steps.iter().any(reserves),
        "{:?}",
        first.plan()
    );
    round(&mut cell, &[]);
    assert_eq!(cell.shard(1).standby, Some(outgoing));
    assert_eq!(hosts_of(&cell.volume(1)), entries);
    let attached = cell.fixture.world.events()[calls..]
        .iter()
        .any(|event| matches!(event, Event::Attach(..) | Event::Detach(..)));
    assert!(!attached);
    cell.clean();
}
