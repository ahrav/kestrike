use std::collections::{BTreeMap, BTreeSet};

use super::ended::{Boot, CASE, Case, Ended};
use super::*;
use crate::failover::restart::Check;
use crate::host::{Exit, Refusal};

const OBSERVE: u64 = 400;
const ROOTS: std::ops::RangeInclusive<u64> = 1..=8;
const FORMS: [Ended; 2] = [Ended::Removed, Ended::Unheld];
const DONE: &[&str] = &["report", "register", "lineage", "report"];
const ONE_REPORT: &[&str] = &["report"];

pub(super) struct Row {
    pub(super) case: Case,
    pub(super) report: Report,
}

pub(super) fn armed(config: &Config, case: Case) -> Row {
    CASE.with(|armed| *armed.borrow_mut() = Some(case));
    let report = run(config);
    let case = CASE.with(|armed| armed.borrow_mut().take());
    let case = case.expect("the armed case");
    let report = report.unwrap_or_else(|stopped| panic!("{stopped:?}: {:?}", case.trace));
    Row { case, report }
}

#[test]
#[should_panic(expected = "an ended case is armed")]
fn a_shared_run_refuses_an_armed_ended_case() {
    let config = Config::reenroll(1);
    let warmed = run_shared(&config).map(|_| ());
    assert_eq!(warmed, Ok(()), "the run with no case");
    CASE.with(|armed| *armed.borrow_mut() = Some(case_of(None, None)));
    let _ = run_shared(&config);
}

fn recording_of(config: &Config) -> Recording {
    Recording {
        identity: config.identity(),
        tape: Vec::new(),
    }
}

#[test]
#[should_panic(expected = "a wait-ahead run is armed")]
fn a_shared_run_refuses_an_armed_wait_ahead_run() {
    let config = Config::reenroll(1);
    let warmed = run_shared(&config).map(|_| ());
    assert_eq!(warmed, Ok(()), "the run with no case");
    let _ahead = owners::Ahead::run(0);
    let _ = run_shared(&config);
}

#[test]
#[should_panic(expected = "a wait-ahead run is armed")]
fn a_replay_refuses_an_armed_wait_ahead_run() {
    let config = Config::reenroll(1);
    let _ahead = owners::Ahead::run(0);
    let _ = replay(&config, &recording_of(&config));
}

struct LostAtAdmission;

impl LostAtAdmission {
    fn hold() -> Self {
        handoff_faults::LOST_AT_ADMISSION.set(true);
        Self
    }
}

impl Drop for LostAtAdmission {
    fn drop(&mut self) {
        handoff_faults::LOST_AT_ADMISSION.set(false);
    }
}

#[test]
#[should_panic(expected = "LOST_AT_ADMISSION is armed")]
fn a_shared_run_refuses_a_target_lost_at_admission() {
    let config = Config::reenroll(1);
    let warmed = run_shared(&config).map(|_| ());
    assert_eq!(warmed, Ok(()), "the run with no case");
    let _lost = LostAtAdmission::hold();
    let _ = run_shared(&config);
}

#[test]
#[should_panic(expected = "LOST_AT_ADMISSION is armed")]
fn a_replay_refuses_a_target_lost_at_admission() {
    let config = Config::reenroll(1);
    let _lost = LostAtAdmission::hold();
    let _ = replay(&config, &recording_of(&config));
}

#[test]
#[should_panic(expected = "the replacement media are seeded, and a replay")]
fn a_replay_refuses_seeded_replacement_media() {
    let config = Config::reenroll(1);
    let _seeded = volumes::Seeded::hold(1);
    let _ = replay(&config, &recording_of(&config));
}

#[test]
#[should_panic(expected = "the replacement media are seeded, and a shared run")]
fn a_shared_run_refuses_seeded_replacement_media() {
    let config = Config::reenroll(1);
    let warmed = run_shared(&config).map(|_| ());
    assert_eq!(warmed, Ok(()), "the run with no case");
    let _seeded = volumes::Seeded::hold(1);
    let _ = run_shared(&config);
}

#[test]
#[should_panic(expected = "NO_RETRY is armed, and a shared run")]
fn a_shared_run_refuses_a_held_no_retry() {
    let config = Config::reenroll(1);
    let warmed = run_shared(&config).map(|_| ());
    assert_eq!(warmed, Ok(()), "the run with no case");
    let _no_retry = crate::host::recover::NoRetry::set();
    let _ = run_shared(&config);
}

#[test]
#[should_panic(expected = "NO_RETRY is armed, and a replay")]
fn a_replay_refuses_a_held_no_retry() {
    let config = Config::reenroll(1);
    let _no_retry = crate::host::recover::NoRetry::set();
    let _ = replay(&config, &recording_of(&config));
}

#[test]
fn a_replay_of_another_identity_s_recording_stops_ahead_of_an_armed_case() {
    let config = Config::reenroll(1);
    let recording = recording_of(&Config::reenroll(2));
    assert_ne!(recording.identity, config.identity());
    let before = replays();
    CASE.with(|armed| *armed.borrow_mut() = Some(case_of(None, None)));
    let stopped = replay(&config, &recording).map(|_| ());
    let armed = CASE.with(|armed| armed.borrow_mut().take());
    assert!(armed.is_some(), "the case stays armed");
    let identity = matches!(stopped, Err(Stopped::Identity { .. }));
    assert!(identity, "{stopped:?}");
    assert_eq!(replays(), before);
}

#[test]
#[should_panic(expected = "an ended case is armed")]
fn a_replay_refuses_an_armed_ended_case() {
    let config = Config::reenroll(1);
    let recording = Recording {
        identity: config.identity(),
        tape: Vec::new(),
    };
    CASE.with(|armed| *armed.borrow_mut() = Some(case_of(None, None)));
    let _ = replay(&config, &recording);
}

pub(super) fn case_of(ended: Option<Ended>, detach: Option<(usize, u64)>) -> Case {
    Case {
        ended,
        detach,
        observe: OBSERVE,
        ..Case::default()
    }
}

fn fired(report: &Report) -> BTreeSet<String> {
    let catalog = crate::failover::report::alarm_tests::catalog();
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "a sealed record the production readers refuse");
    alarms::rows(&alarms::fired(&catalog, &inputs))
}

fn rows_of(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// `silenced` returns each shard with a `StandbySilent` blocker on any tick exactly once, in ascending order.
fn silenced(report: &Report) -> Vec<u32> {
    use crate::failover::zone_loop::status::Blocker;
    let silent = (report.recon.blockers.iter())
        .filter(|(_, _, blocker, _)| *blocker == Blocker::StandbySilent)
        .map(|&(_, shard, ..)| shard);
    silent.collect::<BTreeSet<_>>().into_iter().collect()
}

type Taken<'r> = (u32, u64, Option<&'r str>, &'r [&'static str]);

fn takeovers(report: &Report) -> Vec<Taken<'_>> {
    (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.refused.as_deref() != Some("Stopped"))
        .map(|attempt| {
            let refused = attempt.refused.as_deref();
            (attempt.shard, attempt.host, refused, &attempt.commands[..])
        })
        .collect()
}

fn unheld() -> Exit {
    Exit::Refused(Refusal::Restart(Check::Unheld))
}

fn unheld_parks(row: &Row) -> Vec<(u32, u64)> {
    let trace = &row.case.trace;
    let mut parked = Vec::new();
    for park in &row.report.hosts.parks {
        if park.exit != unheld() {
            assert_eq!(park.published, 0, "{park:?}: {trace:?}");
            continue;
        }
        assert_eq!(park.commands, ONE_REPORT, "{trace:?}");
        assert!(park.in_periods.is_empty(), "{:?}", park.in_periods);
        assert!(park.periods > 0, "{park:?}");
        assert!(park.published >= park.periods, "{park:?}");
        assert_eq!(park.left, None, "{park:?}");
        parked.push((park.shard, park.host));
    }
    parked.sort_unstable();
    parked
}

fn judge(row: &Row, taken: &[Taken<'_>], parked: &[(u32, u64)], alarms: &[&str]) {
    let (case, report) = (&row.case, &row.report);
    assert_eq!(takeovers(report), taken, "{:?}", case.trace);
    assert_eq!(unheld_parks(row), parked, "{:?}", case.trace);
    let volumes = report.evidence.volumes;
    let asked = (volumes.flip_requests, volumes.void_requests);
    assert_eq!(asked, (0, 0), "{:?}", case.trace);
    assert!(report.hosts.parked_published.is_empty());
    let fired = fired(report);
    assert_eq!(fired, rows_of(alarms), "{:?}", case.trace);
    let (inputs, _) = super::alarms::inputs(&report.alarm_log);
    assert!(
        !fired.contains(super::alarms::CAUSED) || super::alarms::yielded(&inputs),
        "standby-silent fired ahead of three unhealthy reports of a named standby: {:?}",
        case.trace
    );
    assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{:?}", case.trace);
    let keeps = match case.detach {
        None => Verdict::Pass,
        Some(_) => Verdict::Unrun(oracles::NO_CRASH),
    };
    assert_eq!(report.verdicts.keeps_volume, keeps, "{:?}", case.trace);
    if case.detach.is_some() {
        assert_eq!(report.recon.unordered, 0, "{:?}", report.recon.breaks);
    }
}

const LOSS_KEPT: [&str; 4] = [
    "host-silent",
    "owner-attach-ended",
    "owner-stalled",
    "shard-silent",
];

#[test]
fn a_lost_host_s_successors_park_on_their_refusal_and_page_where_its_registrations_end_with_it() {
    let held = |refusal, commands| {
        [
            (1, 1004, refusal, commands),
            (2, 1004, refusal, commands),
            (3, 1006, refusal, commands),
        ]
    };
    let paged = [&LOSS_KEPT[..], &["hold-no-holder"]].concat();
    for root in ROOTS {
        let kept = armed(&Config::reenroll(root), case_of(None, None));
        judge(&kept, &held(None, DONE), &[], &LOSS_KEPT);
        assert!(kept.case.removed.is_empty());
        for form in FORMS {
            let row = armed(&Config::reenroll(root), case_of(Some(form), None));
            let parked = [(1, 1004), (2, 1004), (3, 1006)];
            judge(&row, &held(Some("Holder"), ONE_REPORT), &parked, &paged);
            assert_eq!(row.case.removed, [(0, true), (1, true), (2, true)]);
            let table = match form {
                Ended::Removed => "-[]t0",
                Ended::Unheld => "-[0]t0",
            };
            let tables = &row.case.tables;
            assert!(tables[..3].iter().all(|shown| shown == table), "{tables:?}");
        }
    }
}

#[test]
fn a_detached_owner_s_successor_parks_on_its_refusal_and_pages_where_its_registration_ends() {
    let narrow = [
        "hold-device",
        "owner-attach-ended",
        "owner-stalled",
        "producer-missing",
        "shard-blocked",
        "shard-silent",
        "standby-silent",
    ];
    for root in ROOTS {
        for lead in [20, 60] {
            for form in [None, Some(Ended::Removed), Some(Ended::Unheld)] {
                let ends = form.is_some();
                let refusal = ends.then_some("Holder");
                let commands = if ends { ONE_REPORT } else { DONE };
                let stands: &[&str] = match ends {
                    true => &["blocked-stuck", "hold-no-holder"],
                    false => &[],
                };

                let detached = |cell| Case {
                    rerun: Some(hosts::HELD_RERUN_ROUNDS),
                    ..case_of(form, Some((cell, lead)))
                };
                let alarms = [&narrow[..], stands].concat();
                let row = armed(&Config::settle(root), detached(0));
                let parked: &[(u32, u64)] = if ends { &[(1, 1004)] } else { &[] };
                judge(&row, &[(1, 1004, refusal, commands)], parked, &alarms);
                assert_eq!(row.case.removed.len(), usize::from(ends));
                let yields =
                    "H0, whose owner process lost its device, reads unhealthy and yields its role";
                assert_eq!(silenced(&row.report), [4], "{yields}");

                let row = armed(&Config::settle(root), detached(3));
                let parked: &[(u32, u64)] = if ends { &[(4, 1001)] } else { &[] };
                judge(&row, &[(4, 1001, refusal, commands)], parked, &alarms);
                assert_eq!(row.case.removed.len(), usize::from(ends));
                let yields =
                    "H3, whose owner process lost its device, reads unhealthy and yields its roles";
                assert_eq!(silenced(&row.report), [1, 2], "{yields}");
            }
        }
    }
}

#[test]
fn control_an_unheld_park_that_publishes_nothing_fails_the_host_rule_and_fires_no_page() {
    let silent = Case {
        silent: true,
        ..case_of(Some(Ended::Removed), None)
    };
    let row = armed(&Config::reenroll(1), silent);
    let published: Vec<u32> = (row.report.hosts.parks.iter())
        .map(|park| park.published)
        .collect();
    assert_eq!(published, [0, 0, 0]);
    let unpaged = [&LOSS_KEPT[..], &["producer-missing", "moved-unserved"]].concat();
    assert_eq!(
        fired(&row.report),
        rows_of(&unpaged),
        "no row of the park's refusal fires, and each shard's one move behind a successor that never serves does"
    );
    let first = &row.report.hosts.parks[0];
    let at = format!("shard {} host {}", first.shard, first.host);
    let rule = "a restart parked for want of a holder published no parked status";
    assert_eq!(hosts::UNHELD_SILENT, rule);
    assert_eq!(hosts::expected(&row.report), Verdict::Fail(rule, at));
    let standing = armed(&Config::reenroll(1), case_of(Some(Ended::Removed), None));
    let judged = hosts::expected(&standing.report);
    assert_eq!(judged, Verdict::Unrun(hosts::TAKEOVERS));
}

const PAGE: &str = "page";
const TICKET: &str = "ticket";
const PARKED_UNHELD: &str = "parked/-/false/unheld";
const HANDED_AT: usize = hosts::HANDED;
const H0: u64 = 1001;
const H3: u64 = 1004;
const H5: u64 = 1006;
const SMALL_OWNERS: [u64; 6] = [H0, H0, H0, H3, 1003, 1005];

type Fired = Vec<(&'static str, &'static str)>;

struct Pages {
    fired: BTreeMap<String, (&'static str, i64)>,
    /// `paged` stores the distinct `alarm.series` values for `hold-no-holder` firings.
    paged: BTreeSet<String>,
    /// `parked` stores one set per report of `host` from the event on: the `(shard, volume)` pairs of its
    /// entries whose phase is `parked` and whose recovery check is `unheld`.
    parked: Vec<Held>,
    entries: BTreeSet<String>,
}

type Held = BTreeSet<(u64, String)>;

impl Pages {
    fn rows(&self) -> Vec<(&str, &str)> {
        let fired = self.fired.iter();
        fired
            .map(|(row, (severity, _))| (row.as_str(), *severity))
            .collect()
    }

    fn first(&self, row: &str) -> Option<(&'static str, i64)> {
        self.fired.get(row).copied()
    }

    fn round(&self, row: &str) -> Option<i64> {
        self.first(row).map(|(_, round)| round)
    }
}

fn pages(row: &Row, cells: &[usize], host: u64) -> Pages {
    use crate::failover::report::alarm_tests::Input;
    let catalog = crate::failover::report::alarm_tests::catalog();
    let (inputs, refused) = alarms::inputs(&row.report.alarm_log);
    assert_eq!(refused, 0, "a sealed record the production readers refuse");
    let event = row.case.event.expect("the case's event");
    let event = i64::try_from(event).expect("the event's round");
    let from_event = |at_us: u64| i64::try_from(at_us / ROUND_US).expect("a round") - event;
    let (mut fired, mut paged) = (BTreeMap::new(), BTreeSet::new());
    for alarm in alarms::fired(&catalog, &inputs) {
        if alarm.row == "hold-no-holder" {
            paged.insert(alarm.series.clone());
        }
        let first = fired
            .entry(alarm.row.clone())
            .or_insert((alarm.severity, i64::MAX));
        first.1 = first.1.min(from_event(alarm.at_us));
    }
    let shard_of = |cell: &usize| u64::try_from(*cell).expect("a cell") + 1;
    let shards: Vec<u64> = cells.iter().map(shard_of).collect();
    let label = |value: &serde_json::Value| value.as_str().unwrap_or("-").to_owned();
    let (mut parked, mut entries) = (Vec::new(), BTreeSet::new());
    let observed = 0..i64::try_from(row.case.observe).expect("the case's rounds");
    for input in &inputs {
        let Input::Record {
            at_us,
            source: "report",
            view,
        } = input
        else {
            continue;
        };
        let sealed = observed.contains(&from_event(*at_us));
        if !sealed || view["writer"]["host"].as_u64() != Some(host) {
            continue;
        }
        let listed = view["entries"].as_array().expect("the report's entries");
        let held = |entry: &&serde_json::Value| {
            entry["phase"] == "parked" && entry["recovery"]["check"] == "unheld"
        };
        let pair = |entry: &serde_json::Value| {
            let shard = entry["shard"].as_u64().expect("an entry's shard");
            (shard, label(&entry["volume"]))
        };
        parked.push(listed.iter().filter(held).map(pair).collect());
        let own = |entry: &&serde_json::Value| {
            let shard = entry["shard"].as_u64();
            shard.is_some_and(|shard| shards.contains(&shard))
        };
        for entry in listed.iter().filter(own) {
            entries.insert(format!(
                "{}/{}/{}/{}",
                label(&entry["phase"]),
                label(&entry["withdrawal"]),
                entry["flip"],
                label(&entry["recovery"]["check"])
            ));
        }
    }
    Pages {
        fired,
        paged,
        parked,
        entries,
    }
}

fn held(row: &Row, cells: &[usize]) -> Held {
    let pair = |cell: &usize| {
        let shard = u64::try_from(*cell).expect("a cell") + 1;
        (shard, row.case.volumes[*cell].as_str().to_owned())
    };
    cells.iter().map(pair).collect()
}

fn with_row(rows: &[(&'static str, &'static str)], row: (&'static str, &'static str)) -> Fired {
    let mut rows = [rows, &[row]].concat();
    rows.sort_unstable();
    rows
}

fn moves(case: &Case) -> Vec<usize> {
    let owners = |cell: usize| case.owners.iter().filter(|seen| seen.0 == cell).count();
    let cells = 0..case.not_live.len();
    cells.map(|cell| owners(cell).saturating_sub(1)).collect()
}

fn still(row: &Row) {
    let (case, report) = (&row.case, &row.report);
    assert_eq!(takeovers(report), [], "{:?}", case.trace);
    assert!(
        moves(case).iter().all(|&moved| moved == 0),
        "{:?}",
        case.owners
    );
    assert!(
        case.flips.iter().all(|&flips| flips == 0),
        "{:?}",
        case.flips
    );
    assert_eq!(report.evidence.volumes.flip_requests, 0, "{:?}", case.trace);
    assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{:?}", case.trace);
    assert_eq!(standing(row), [""; 0], "{:?}", case.trace);
}

fn standing(row: &Row) -> Vec<String> {
    let (case, hosts) = (&row.case, &row.report.hosts);
    let mut faults = Vec::new();
    for park in hosts.parks.iter().filter(|park| park.exit == unheld()) {
        let until = park.left.as_ref().map_or(u64::MAX, |(round, _)| *round);
        let inside = |round: u64| (park.round..=until).contains(&round);
        let named = |shard: u32, round: u64| shard == park.shard && inside(round);
        for &(round, shard) in &case.nominated {
            if named(shard, round) {
                faults.push(format!("shard {shard} was nominated in round {round}"));
            }
        }
        for &(round, host, shard, _) in &hosts.addressed_witnesses {
            if named(shard, round) {
                let sent = format!("host {host} addressed a witness of shard {shard}");
                faults.push(format!("{sent} in round {round}"));
            }
        }
    }
    faults
}

fn parked_series(row: &Row) -> BTreeSet<String> {
    let series = |(shard, host): (u32, u64)| {
        let cell = usize::try_from(shard).expect("a shard") - 1;
        let volume = serde_json::Value::from(row.case.volumes[cell].as_str());
        format!("{host}/{shard}/{volume}")
    };
    unheld_parks(row).into_iter().map(series).collect()
}

fn keeps_its_owners(row: &Row, placed: &[u64]) {
    let (case, report) = (&row.case, &row.report);
    let tried = &report.hosts.takeovers;
    assert!(tried.is_empty(), "{tried:?}: {:?}", case.trace);
    let owners = |cell: usize| -> BTreeSet<u64> {
        let seen = case.owners.iter().filter(|seen| seen.0 == cell);
        seen.map(|&(_, owner, ..)| owner).collect()
    };
    let owners: Vec<_> = (0..case.not_live.len()).map(owners).collect();
    let placed: Vec<_> = placed
        .iter()
        .map(|&owner| BTreeSet::from([owner]))
        .collect();
    assert_eq!(owners, placed, "{:?}", case.owners);
}

fn gate_end(report: &Report) -> (crate::failover::rollout::State, Option<&str>) {
    let (_, _, state, reason) = report.waves.states.last().expect("a gate state");
    (*state, reason.as_deref())
}

fn reboot(member: Option<usize>, read: (Option<u64>, u64), form: (Boot, bool)) -> Case {
    Case {
        boot: Some(form.0),
        down: Some(2),
        plain: true,
        member,
        grace: read.0,
        silent: form.1,
        observe: read.1,
        ..Case::default()
    }
}

fn rebooted(root: u64, member: Option<usize>, read: (Option<u64>, u64), form: (Boot, bool)) -> Row {
    let cell = restarting::Cell::Latency;
    armed(&Config::restart(root, cell), reboot(member, read, form))
}

fn handed_over(root: u64, grace: Option<u64>, silent: bool) -> Row {
    let case = Case {
        handed: true,
        grace,
        silent,
        observe: 600,
        ..Case::default()
    };
    armed(&Config::planned_handoff(root), case)
}

#[test]
fn a_rebooted_owner_s_parked_restart_pages_two_rounds_behind_the_crash() {
    let kept_rows = [("owner-stalled", TICKET)];
    for root in ROOTS {
        let kept = rebooted(root, None, (None, OBSERVE), (Boot::Kept, false));
        assert_eq!(pages(&kept, &[3], H3).rows(), kept_rows);
        assert_eq!(kept.case.not_live, [0, 0, 0, 20, 0, 0]);
        keeps_its_owners(&kept, &SMALL_OWNERS);
        assert_eq!(kept.case.through, kept.case.not_live);
        assert!(kept.case.removed.is_empty());
        assert!(kept.report.hosts.parks.is_empty());

        let paged = rebooted(root, None, (None, OBSERVE), (Boot::Crash, false));
        let read = pages(&paged, &[3], H3);
        let rows = with_row(&kept_rows, ("hold-no-holder", PAGE));
        assert_eq!(read.rows(), rows, "{:?}", paged.case.trace);
        assert_eq!(read.first("hold-no-holder"), Some((PAGE, 2)));
        assert_eq!(read.parked, vec![held(&paged, &[3]); 40]);
        assert_eq!(read.entries, rows_of(&[PARKED_UNHELD]));
        assert_eq!(paged.case.removed, [(3, true)]);
        assert_eq!(paged.case.tables[3], "-[]t0");
        assert_eq!(paged.case.not_live, [0, 0, 0, 400, 0, 0]);
        assert_eq!(parked_series(&paged), read.paged);
        assert_eq!(unheld_parks(&paged), [(4, H3)]);
        still(&paged);

        let silent = rebooted(root, None, (None, OBSERVE), (Boot::Crash, true));
        let read = pages(&silent, &[3], H3);
        let rows = with_row(&kept_rows, ("producer-missing", TICKET));
        assert_eq!(read.rows(), rows, "{:?}", silent.case.trace);
        assert_eq!(read.first("producer-missing"), Some((TICKET, 22)));
        assert_eq!(read.parked, vec![Held::new(); 40]);
        assert!(read.entries.is_empty(), "{:?}", read.entries);
        assert_eq!(silent.case.not_live, paged.case.not_live);
        let at = "shard 4 host 1004".to_owned();
        let judged = hosts::expected(&silent.report);
        assert_eq!(judged, Verdict::Fail(hosts::UNHELD_SILENT, at));
    }
}

#[test]
fn past_the_restart_grace_a_parked_restart_keeps_its_record_and_a_silent_one_loses_it() {
    let read = (Some(100), 600);
    let stalled = [("owner-stalled", TICKET)];
    let refused = |shard, host| (shard, host, Some("Holder"), ONE_REPORT);
    let one = (None, vec![3], H3, vec![refused(4, H0)]);
    let taken = vec![refused(1, H3), refused(2, H3), refused(3, H5)];
    let three = (Some(0), vec![0, 1, 2], H0, taken);
    for root in ROOTS {
        for (member, cells, host, taken) in [&one, &three] {
            let dark = |cell: usize| if cells.contains(&cell) { 600 } else { 0 };
            let dark: Vec<u32> = (0..6).map(dark).collect();

            let paged = rebooted(root, *member, read, (Boot::Crash, false));
            let found = pages(&paged, cells, *host);
            let rows = with_row(&stalled, ("hold-no-holder", PAGE));
            assert_eq!(found.rows(), rows, "{:?}", paged.case.trace);
            assert_eq!(found.first("hold-no-holder"), Some((PAGE, 2)));
            assert_eq!(found.parked, vec![held(&paged, cells); 60]);
            assert_eq!(found.entries, rows_of(&[PARKED_UNHELD]));
            assert_eq!(paged.case.not_live, dark, "{:?}", paged.case.trace);
            assert_eq!(parked_series(&paged), found.paged);
            still(&paged);

            let silent = rebooted(root, *member, read, (Boot::Crash, true));
            let found = pages(&silent, cells, *host);
            let rows = with_row(&stalled, ("producer-missing", TICKET));
            assert_eq!(found.rows(), rows, "{:?}", silent.case.trace);
            assert_eq!(found.first("producer-missing"), Some((TICKET, 22)));
            assert_eq!(found.parked, vec![Held::new(); 60]);
            assert_eq!(takeovers(&silent.report), *taken, "{:?}", silent.case.trace);
            let moved: Vec<usize> = (0..6)
                .map(|cell| usize::from(cells.contains(&cell)))
                .collect();
            assert_eq!(moves(&silent.case), moved, "{:?}", silent.case.owners);
            assert_eq!(silent.case.not_live, dark, "{:?}", silent.case.trace);
        }
    }
}

#[test]
fn a_handoff_target_parked_behind_the_outgoing_host_s_removed_registration_pages_and_halts_the_gate()
 {
    use crate::failover::rollout::State;
    let both = [
        ("owner-stalled", TICKET),
        ("shard-silent", TICKET),
        ("wave-halted", PAGE),
    ];
    for root in ROOTS {
        let paged = handed_over(root, None, false);
        let read = pages(&paged, &[HANDED_AT], H5);
        let rows = with_row(&both, ("hold-no-holder", PAGE));
        assert_eq!(read.rows(), rows, "{:?}", paged.case.trace);
        let page = read.round("hold-no-holder").expect("the page");
        assert!((10..=11).contains(&page), "the page fired at {page}");
        assert_eq!(read.round("wave-halted"), Some(page + 2));
        let (ahead, parked) = read.parked.split_at(1);
        assert_eq!(ahead, [Held::new()]);
        assert_eq!(parked, vec![held(&paged, &[HANDED_AT]); 59]);
        assert!(read.entries.contains(PARKED_UNHELD), "{:?}", read.entries);
        let halted = (State::Halted, Some("RestartRefused"));
        assert_eq!(gate_end(&paged.report), halted);
        assert_eq!(paged.case.removed, [(HANDED_AT, true)]);
        let removed = "the outgoing host's registration is removed and no host crashes";
        let traced = |line: &String| line.contains(removed);
        assert_eq!(
            paged.case.trace.iter().filter(|line| traced(line)).count(),
            1
        );
        assert_eq!(paged.report.hosts.host_losses, 0);
        assert_eq!(paged.case.tables[HANDED_AT], "-[]t0");
        assert_eq!(paged.case.not_live, [0, 0, 600, 0, 0, 0]);
        assert_eq!(parked_series(&paged), read.paged);
        assert_eq!(unheld_parks(&paged), [(3, H5)]);
        still(&paged);

        let silent = handed_over(root, None, true);
        let read = pages(&silent, &[HANDED_AT], H5);
        let rows = with_row(&both, ("producer-missing", TICKET));
        assert_eq!(read.rows(), rows, "{:?}", silent.case.trace);
        let halt = read.round("wave-halted").expect("the gate's halt");
        assert!((576..=577).contains(&halt), "the gate halted at {halt}");
        assert_eq!(read.parked, vec![Held::new(); 60]);
        let halted = (State::Halted, Some("ProgressUnverified"));
        assert_eq!(gate_end(&silent.report), halted);
        assert_eq!(silent.case.not_live, paged.case.not_live);
        assert_eq!(takeovers(&silent.report), []);
    }
}

#[test]
fn past_the_restart_grace_a_parked_target_brings_no_takeover_and_a_silent_one_brings_one() {
    let refused = |host| (3, host, Some("Holder"), ONE_REPORT);
    let taken = [refused(1003)];
    let named = [(3, 1003), (5, 1005)];
    let yields = "H5, the silent target, reads unhealthy: the loop names 1005 standby of shard 5 in its place. \
                  Behind the transfer it names 1003, which did not own shard 3, and 1003's takeover is refused \
                  there, the second move with no served tenure, so the loop names no further host for shard 3";
    let halted = [
        ("owner-stalled", TICKET),
        ("shard-silent", TICKET),
        ("wave-halted", PAGE),
    ];
    for root in ROOTS {
        let paged = handed_over(root, Some(100), false);
        let read = pages(&paged, &[HANDED_AT], H5);
        let rows = with_row(&halted, ("hold-no-holder", PAGE));
        assert_eq!(read.rows(), rows, "{:?}", paged.case.trace);
        let (ahead, parked) = read.parked.split_at(1);
        assert_eq!(ahead, [Held::new()]);
        assert_eq!(parked, vec![held(&paged, &[HANDED_AT]); 59]);
        assert_eq!(paged.case.not_live, [0, 0, 600, 0, 0, 0]);
        assert_eq!(parked_series(&paged), read.paged);
        assert_eq!(unheld_parks(&paged), [(3, H5)]);
        still(&paged);

        let silent = handed_over(root, Some(100), true);
        let read = pages(&silent, &[HANDED_AT], H5);
        let rows = with_row(&halted, ("producer-missing", TICKET));
        let rows = with_row(&rows, ("owner-attach-ended", TICKET));
        let rows = with_row(&rows, (alarms::CAUSED, TICKET));
        let rows = with_row(&rows, ("moved-unserved", PAGE));
        let rows = with_row(&rows, ("no-standby-past-target", TICKET));
        assert_eq!(read.rows(), rows, "{:?}", silent.case.trace);
        let (inputs, _) = alarms::inputs(&silent.report.alarm_log);
        assert!(alarms::yielded(&inputs), "{yields}");
        let silenced = silenced(&silent.report);
        assert_eq!(silenced, [5], "{yields}");
        let designated: Vec<(u32, u64)> = (silent.report.recon.designations.iter())
            .map(|designation| (designation.shard, designation.host))
            .collect();
        assert_eq!(designated, named, "{yields}");
        assert!(read.parked.iter().all(Held::is_empty), "{:?}", read.parked);
        assert_eq!(takeovers(&silent.report), taken, "{:?}", silent.case.trace);
        assert_eq!(moves(&silent.case), [0, 0, 1, 0, 0, 0]);
        assert_eq!(silent.case.not_live[HANDED_AT], 600);
    }
}

#[test]
fn a_returned_zone_s_parked_restarts_page_on_each_of_its_six_volumes() {
    let zone = |boot, silent| Case {
        boot: Some(boot),
        silent,
        observe: OBSERVE,
        ..Case::default()
    };
    let tickets = [
        ("fresh-held-zone-host", TICKET),
        ("host-silent", TICKET),
        ("need-fresh", TICKET),
        ("owner-stalled", TICKET),
        ("shard-silent", TICKET),
    ];
    for root in ROOTS {
        let kept = armed(&Config::zone_loss(root), zone(Boot::Kept, false));
        assert_eq!(pages(&kept, &[0, 1, 2], H0).rows(), tickets);
        assert_eq!(kept.case.not_live, [78, 78, 78, 78, 78, 78, 0, 0]);
        keeps_its_owners(&kept, &[&SMALL_OWNERS[..], &[2001, 2004]].concat());
        assert_eq!(kept.case.through, kept.case.not_live);
        assert!(kept.report.hosts.parks.is_empty());

        let paged = armed(&Config::zone_loss(root), zone(Boot::Crash, false));
        let read = pages(&paged, &[0, 1, 2], H0);
        let rows = with_row(&tickets, ("hold-no-holder", PAGE));
        assert_eq!(read.rows(), rows, "{:?}", paged.case.trace);
        assert_eq!(read.first("hold-no-holder"), Some((PAGE, 60)));
        let all = held(&paged, &[0, 1, 2]);
        assert!(!read.parked.is_empty(), "a report of the returned host");
        assert!(
            read.parked.iter().all(|set| *set == all),
            "{:?}",
            read.parked
        );
        assert_eq!(read.entries, rows_of(&[PARKED_UNHELD]));
        assert_eq!(paged.case.removed.len(), 6);
        assert_eq!(paged.case.not_live, [400, 400, 400, 400, 400, 400, 0, 0]);
        let parked = parked_series(&paged);
        assert_eq!(parked.len(), 6, "{parked:?}");
        assert_eq!(parked, read.paged);
        still(&paged);

        let silent = armed(&Config::zone_loss(root), zone(Boot::Crash, true));
        let read = pages(&silent, &[0, 1, 2], H0);
        let rows = with_row(&tickets, ("producer-missing", TICKET));
        assert_eq!(read.rows(), rows, "{:?}", silent.case.trace);
        assert!(read.parked.iter().all(Held::is_empty), "{:?}", read.parked);
        assert_eq!(silent.case.not_live, paged.case.not_live);
    }
}

#[test]
fn a_serving_owner_whose_registration_ends_withdraws_with_a_ticket_and_no_page() {
    let rows = ["blocked-stuck", "owner-stalled", "shard-blocked"].map(|row| (row, TICKET));
    for root in ROOTS {
        for form in FORMS {
            for silent in [false, true] {
                let case = Case {
                    live: true,
                    silent,
                    ..case_of(Some(form), Some((3, 20)))
                };
                let row = armed(&Config::settle(root), case);
                let name = format!("root {root} {form:?} silent {silent}");
                let read = pages(&row, &[3], H3);
                assert_eq!(read.rows(), rows, "{name}: {:?}", row.case.trace);
                assert_eq!(read.first("shard-blocked"), Some((TICKET, 14)), "{name}");
                // A status every 2 rounds: the hold's third is at round 14, its first at 10 and its 91st at 190.
                assert_eq!(read.first("blocked-stuck"), Some((TICKET, 190)), "{name}");
                assert!(read.parked.iter().all(Held::is_empty), "{name}");
                let withdrawn = |entry: &&String| entry.starts_with("withdrawn/");
                let withdrawn: Vec<&String> = read.entries.iter().filter(withdrawn).collect();
                assert_eq!(withdrawn, ["withdrawn/unheld/false/-"], "{name}");
                assert_eq!(row.case.removed, [(3, true)], "{name}");
                assert_eq!(row.case.not_live, [0, 0, 0, 399, 0, 0], "{name}");
                assert!(row.report.hosts.parks.is_empty(), "{name}");
                still(&row);
            }
        }
    }
}

#[test]
fn control_a_park_s_status_under_another_volume_pages_on_another_series() {
    let case = Case {
        renamed: true,
        ..reboot(None, (None, OBSERVE), (Boot::Crash, false))
    };
    let row = armed(&Config::restart(1, restarting::Cell::Latency), case);
    let read = pages(&row, &[3], H3);
    assert_eq!(read.first("hold-no-holder"), Some((PAGE, 2)));
    let series = |volume: &str| format!("{H3}/4/{}", serde_json::Value::from(volume));
    let other = ended::other_volume();
    assert_eq!(read.paged, rows_of(&[&series(other.as_str())]));
    let parked = parked_series(&row);
    assert_eq!(parked, rows_of(&[&series(row.case.volumes[3].as_str())]));
    assert_ne!(parked, read.paged);
    let hosted = |series: &BTreeSet<String>| -> BTreeSet<String> {
        let cut = |series: &String| series.rsplit_once('/').map(|(shard, _)| shard.to_owned());
        series.iter().filter_map(cut).collect()
    };
    assert_eq!(hosted(&parked), hosted(&read.paged));
}

#[test]
fn control_a_takeover_that_starts_against_a_standing_park_and_refuses_ahead_of_its_write_fails_it()
{
    let read = (Some(100), 600);
    let mut paged = rebooted(1, None, read, (Boot::Crash, false));
    assert_eq!(standing(&paged), [""; 0]);
    let silent = rebooted(1, None, read, (Boot::Crash, true));
    let nominated: Vec<(u64, u32)> = (silent.case.nominated.iter().copied())
        .filter(|(_, shard)| *shard == 4)
        .collect();
    let witnesses: Vec<_> = (silent.report.hosts.addressed_witnesses.iter().copied())
        .filter(|(.., shard, _)| *shard == 4)
        .collect();
    let [(nominated_in, _)] = nominated[..] else {
        panic!("one nomination of shard 4: {nominated:?}");
    };
    let [(sent_in, host, ..)] = witnesses[..] else {
        panic!("one witness of shard 4: {witnesses:?}");
    };
    let takes = |attempt: &&hosts::Attempt| (attempt.shard, attempt.host) == (4, host);
    let attempt = silent.report.hosts.takeovers.iter().find(takes);
    let attempt = attempt.expect("the silent park's takeover").clone();
    assert_eq!(attempt.refused.as_deref(), Some("Holder"));
    let unwritten = |consumed: hosts::Consumed| hosts::Consumed {
        wrote: None,
        ..consumed
    };
    paged.case.nominated.extend(nominated);
    paged.report.hosts.addressed_witnesses.extend(witnesses);
    paged.report.hosts.takeovers.push(hosts::Attempt {
        refused: Some("Stopped".to_owned()),
        commands: Vec::new(),
        consumed: attempt.consumed.map(unwritten),
        ..attempt
    });
    assert_eq!(takeovers(&paged.report), []);
    assert!(moves(&paged.case).iter().all(|&moved| moved == 0));
    assert!(paged.case.flips.iter().all(|&flips| flips == 0));
    let faults = [
        format!("shard 4 was nominated in round {nominated_in}"),
        format!("host {host} addressed a witness of shard 4 in round {sent_in}"),
    ];
    assert_eq!(standing(&paged), faults);
}

#[test]
fn control_a_parked_entry_dropped_behind_its_first_page_fails_the_comparison_of_each_report() {
    let case = Case {
        drops: Some((1, 20)),
        ..reboot(Some(0), (None, OBSERVE), (Boot::Crash, false))
    };
    let row = armed(&Config::restart(1, restarting::Cell::Latency), case);
    let read = pages(&row, &[0, 1, 2], H0);
    assert_eq!(read.first("hold-no-holder"), Some((PAGE, 2)));
    let (all, rest) = (held(&row, &[0, 1, 2]), held(&row, &[0, 2]));
    assert_eq!(read.parked, [vec![all; 2], vec![rest; 38]].concat());
    assert!(read.parked.iter().all(|set| !set.is_empty()));
    assert_eq!(read.entries, rows_of(&[PARKED_UNHELD]));
}

#[test]
#[should_panic(
    expected = "a case moves the crash, or sets its down time, for a plain restart alone"
)]
fn control_a_restart_that_is_not_plain_refuses_a_case_that_moves_its_crash() {
    let case = Case {
        plain: false,
        down: None,
        ..reboot(Some(0), (None, OBSERVE), (Boot::Crash, false))
    };
    armed(&Config::restart(1, restarting::Cell::Latency), case);
}

#[test]
#[should_panic(
    expected = "a case moves the crash, or sets its down time, for a plain restart alone"
)]
fn control_a_restart_that_is_not_plain_refuses_a_case_that_sets_its_down_time() {
    let case = Case {
        plain: false,
        ..reboot(None, (None, OBSERVE), (Boot::Crash, false))
    };
    armed(&Config::restart(1, restarting::Cell::Latency), case);
}

#[test]
#[should_panic(expected = "the case's restart grace, in rounds, fits a time in microseconds")]
fn control_a_restart_grace_that_does_not_fit_fails_the_case() {
    rebooted(1, None, (Some(u64::MAX), OBSERVE), (Boot::Crash, false));
}
