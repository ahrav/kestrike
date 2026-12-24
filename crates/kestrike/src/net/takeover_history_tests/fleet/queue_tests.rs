//! This module counts alarm firings on the sealed wave and planned-handoff records with all statuses and with
//! statuses from one report phase at a time.

use std::collections::{BTreeMap, BTreeSet};

use super::super::ROUND_US;
use super::handoff_faults::HandoffFault;
use super::hosts::{REPORT_ROUNDS, WaveCase};
use super::*;
use crate::failover::report::alarm_tests::{Fired, Input, catalog};

/// One firing: its receive round, row, severity and series.
type Firing = (u64, String, &'static str, String);

fn firings(inputs: &[Input]) -> Vec<Firing> {
    let fired = alarms::fired(&catalog(), inputs).into_iter();
    let mut all: Vec<Firing> = fired
        .map(|fired: Fired| {
            let round = fired.at_us / ROUND_US;
            (round, fired.row, fired.severity, fired.series)
        })
        .collect();
    all.sort();
    all
}

fn status_round(input: &Input) -> Option<u64> {
    match input {
        Input::Record {
            at_us,
            source: "status",
            ..
        } => Some(at_us / ROUND_US),
        _ => None,
    }
}

/// `thinned` preserves all other inputs and keeps every status whose receive round is congruent to `phase` modulo
/// `REPORT_ROUNDS`.
fn thinned(inputs: &[Input], phase: u64) -> Vec<Input> {
    let kept =
        |input: &&Input| status_round(input).is_none_or(|round| round % REPORT_ROUNDS == phase);
    inputs.iter().filter(kept).cloned().collect()
}

/// `counted` returns `(pages, tickets)`, counting every severity other than `page` as a ticket.
fn counted(run: &str, form: &str, fired: &[Firing]) -> (usize, usize) {
    let mut rows: BTreeMap<&str, (&str, usize, BTreeSet<&str>, u64)> = BTreeMap::new();
    for (round, row, severity, series) in fired {
        println!("{run}\tfire\t{form}\t{round}\t{row}\t{severity}\t{series}");
        let entry = rows
            .entry(row)
            .or_insert((severity, 0, BTreeSet::new(), *round));
        entry.1 += 1;
        entry.2.insert(series);
    }
    for (row, (severity, count, series, first)) in &rows {
        let series = series.len();
        println!("{run}\trow\t{form}\t{row}\t{severity}\t{count}\t{series}\t{first}");
    }
    let pages = fired.iter().filter(|fired| fired.2 == "page").count();
    let tickets = fired.len() - pages;
    println!("{run}\ttotal\t{form}\t{pages}\t{tickets}");
    (pages, tickets)
}

/// `records` returns whether a zone's last accepted status reads `halted`, and the round of the last status.
fn records(run: &str, inputs: &[Input]) -> (bool, u64) {
    let (mut reports, mut statuses) = (0, 0);
    let mut last = 0;
    let mut phases = BTreeSet::new();
    let mut gates: BTreeMap<String, String> = BTreeMap::new();
    let mut silent: BTreeMap<String, (u64, u64, u32)> = BTreeMap::new();
    let mut missing: BTreeMap<String, String> = BTreeMap::new();
    for input in inputs {
        let Input::Record { at_us, view, .. } = input else {
            continue;
        };
        let round = at_us / ROUND_US;
        let host = view["writer"]["host"].to_string();
        if status_round(input).is_none() {
            reports += 1;
            let read = view["producer"]["missing"].to_string();
            if missing.insert(host.clone(), read.clone()).as_ref() != Some(&read) {
                println!("{run}\tproducer\t{round}\t{host}\t{read}");
            }
            continue;
        }
        statuses += 1;
        last = round;
        phases.insert(round % REPORT_ROUNDS);
        for zone in view["zones"].as_array().into_iter().flatten() {
            let key = format!("{host}/{}", zone["zone"]);
            let gate = format!("{}\t{}", zone["gate"]["state"], zone["gate"]["reason"]);
            if gates.insert(key.clone(), gate.clone()).as_ref() != Some(&gate) {
                println!("{run}\tgate\t{round}\t{key}\t{gate}");
            }
            let count = zone["classes"]["silent"].as_u64().unwrap_or_default();
            match (count > 0, silent.get_mut(&key)) {
                (true, Some(open)) => (open.1, open.2) = (round, open.2 + 1),
                (true, None) => {
                    silent.insert(key, (round, round, 1));
                }
                (false, _) => {
                    if let Some((first, last, held)) = silent.remove(&key) {
                        println!("{run}\tsilent\t{key}\t{first}\t{last}\t{held}\tended");
                    }
                }
            }
        }
    }
    for (key, (first, last, held)) in &silent {
        println!("{run}\tsilent\t{key}\t{first}\t{last}\t{held}\topen");
    }
    for (key, gate) in &gates {
        println!("{run}\tend\t{key}\t{gate}");
    }
    println!("{run}\trecords\t{reports}\t{statuses}\t{phases:?}\t{last}");
    let halted = gates.values().any(|gate| gate.starts_with("\"halted\""));
    (halted, last)
}

struct Seen {
    restarts: usize,
    alarms: Verdict,
    halted: bool,
    last: u64,
    forms: Vec<Vec<Firing>>,
}

impl Seen {
    fn count(&self, form: usize, row: &str) -> usize {
        let of = |fired: &&Firing| fired.1 == row;
        self.forms[form].iter().filter(of).count()
    }

    fn pages(&self, form: usize) -> Vec<&Firing> {
        let page = |fired: &&Firing| fired.2 == "page";
        self.forms[form].iter().filter(page).collect()
    }
}

fn timeline(run: &str, config: &Config) -> Seen {
    let report = run_shared(config).expect("a run inside the limits");
    let alarms = report.alarms();
    println!(
        "{run}\tcredit\t{:?}\t{}\t{alarms:?}",
        report.credit(),
        report.rounds
    );
    let log = &report.waves;
    for (round, zone, host, shard) in &log.admitted {
        println!("{run}\tadmitted\t{round}\t{zone}\t{host}\t{shard}");
    }
    for (zone, host, shard, round) in &log.restarted {
        println!("{run}\trestarted\t{round}\t{zone}\t{host}\t{shard}");
    }
    for (round, zone, color) in &log.colors {
        println!("{run}\tcolor\t{round}\t{zone}\t{color}");
    }
    for (round, zone, state, reason) in &log.states {
        println!("{run}\tstate\t{round}\t{zone}\t{state:?}\t{reason:?}");
    }
    for transfer in &log.transfers {
        let stopped = transfer.stopped.map(|(round, _)| round);
        let (round, from, to) = (transfer.round, transfer.from, transfer.to);
        println!("{run}\ttransfer\t{round}\t{from}\t{to}\t{stopped:?}");
    }
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "{run}");
    let (halted, last) = records(run, &inputs);
    let mut forms = vec![firings(&inputs)];
    counted(run, "fleet", &forms[0]);
    for phase in (0..REPORT_ROUNDS).step_by(reconcile::TICK_ROUNDS as usize) {
        let fired = firings(&thinned(&inputs, phase));
        counted(run, &format!("thin-{phase}"), &fired);
        forms.push(fired);
    }
    Seen {
        restarts: log.admitted.len(),
        alarms,
        halted,
        last,
        forms,
    }
}

fn named(run: &str, root: u64) -> String {
    match root {
        1 => run.to_owned(),
        root => format!("{run}-r{root}"),
    }
}

fn root_1() -> Vec<(String, Config)> {
    let mut runs = vec![
        ("wave".to_owned(), Config::wave(1)),
        ("wave-wide".to_owned(), Config::wave_wide(1)),
    ];
    for case in [
        WaveCase::Apart,
        WaveCase::Unenrolled,
        WaveCase::Refused,
        WaveCase::Retried,
    ] {
        runs.push((format!("wave-{case:?}"), Config::wave_case(1, case)));
    }
    runs.push(("handoff".to_owned(), Config::planned_handoff(1)));
    let ended = Config::planned_handoff_ended(1);
    runs.push(("handoff-ended".to_owned(), ended));
    for fault in HandoffFault::all() {
        let run = format!("fault-{fault:?}");
        runs.push((run, Config::handoff_fault(1, fault)));
    }
    runs
}

#[test]
fn a_done_wave_pages_nobody_and_tickets_shard_silent_at_the_fleet_cadence_alone() {
    for root in [1, 2, 3] {
        let seen = timeline(&named("wave", root), &Config::wave(root));
        assert!(!seen.halted, "root {root}");
        assert_eq!(seen.restarts, 6, "root {root}");
        for form in 0..seen.forms.len() {
            assert!(seen.pages(form).is_empty(), "root {root} form {form}");
            let silent = seen.count(form, "shard-silent");
            let each = if form == 0 { seen.restarts } else { 0 };
            assert_eq!(silent, each, "root {root} form {form}");
        }
    }
    let done = [
        ("wave-wide".to_owned(), Config::wave_wide(1)),
        (
            "wave-Apart".to_owned(),
            Config::wave_case(1, WaveCase::Apart),
        ),
        (
            "wave-Unenrolled".to_owned(),
            Config::wave_case(1, WaveCase::Unenrolled),
        ),
        (
            "wave-Retried".to_owned(),
            Config::wave_case(1, WaveCase::Retried),
        ),
    ];
    for (run, config) in done {
        let seen = timeline(&run, &config);
        assert!(!seen.halted, "{run}");
        for form in 0..seen.forms.len() {
            assert!(seen.pages(form).is_empty(), "{run} form {form}");
        }
    }
}

#[test]
fn a_halted_gate_pages_wave_halted_and_the_refused_wave_pages_hold_device_first() {
    for root in [1, 2, 3] {
        let config = Config::wave_case(root, WaveCase::Refused);
        let seen = timeline(&named("wave-Refused", root), &config);
        assert!(seen.halted, "root {root}");
        for form in 0..seen.forms.len() {
            let pages = seen.pages(form);
            assert_eq!(pages.len(), 3, "root {root} form {form}");
            assert_eq!(pages[0].1, "hold-device", "root {root} form {form}");
            assert_eq!(seen.count(form, "wave-halted"), 1, "root {root}");
        }
    }
    for (run, config) in root_1() {
        let seen = timeline(&run, &config);
        let page = |fired: &&Firing| fired.1 == "wave-halted";
        let at = seen.forms[0].iter().find(page).map(|fired| fired.0);
        assert_eq!(at.is_some(), seen.halted, "{run}");
        for form in 1..seen.forms.len() {
            let phase = (form as u64 - 1) * reconcile::TICK_ROUNDS;
            let kept = seen.last - (seen.last + REPORT_ROUNDS - phase) % REPORT_ROUNDS;
            let paged = seen.count(form, "wave-halted") > 0;
            if paged != seen.halted {
                println!("{run}\trun-end\tthin-{phase}\t{at:?}\t{kept}");
            }
            let ended = at.is_some_and(|at| at > kept);
            assert!(paged == seen.halted || ended, "{run} form {form}");
        }
    }
}

#[test]
fn each_row_a_scenario_states_fires_at_one_status_a_report_period() {
    let mut lacking = Vec::new();
    for (run, config) in root_1() {
        let seen = timeline(&run, &config);
        assert_eq!(seen.alarms, Verdict::Pass, "{run}");
        let alarms::Expected::Rows(stated) = alarms::expected(&config) else {
            panic!("{run} states its set");
        };
        for row in stated {
            let quiet = |form: &usize| seen.count(*form, row) == 0;
            let phases = (1..seen.forms.len()).filter(quiet).count();
            let ended = *row == "wave-halted" && seen.halted;
            if phases > 0 && !ended {
                let fleet = seen.count(0, row);
                println!("{run}\tlacking\t{row}\t{fleet}\t{phases}");
                lacking.push(format!(
                    "{run} {row}: {fleet} at the fleet's cadence, none in {phases} of 5 phases"
                ));
            }
        }
    }
    let count = lacking.len();
    assert!(
        lacking.is_empty(),
        "{count} stated rows:\n{}",
        lacking.join("\n")
    );
}

#[test]
fn a_healthy_wave_fires_its_stated_rows_on_each_root() {
    let mut failed = Vec::new();
    for root in [1, 2, 3] {
        let seen = timeline(&named("wave", root), &Config::wave(root));
        if !seen.alarms.passed() {
            failed.push(format!("root {root}: {:?}", seen.alarms));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn a_planned_handoff_that_its_gate_releases_opens_no_ticket_on_its_target_s_host() {
    let mut opened = Vec::new();
    for root in [1, 2, 3] {
        let config = Config::planned_handoff(root);
        let seen = timeline(&named("handoff", root), &config);
        assert!(!seen.halted, "root {root}");
        for (form, fired) in seen.forms.iter().enumerate() {
            assert!(seen.pages(form).is_empty(), "root {root} form {form}");
            let missing = |fired: &&Firing| fired.1 == "producer-missing";
            for (round, row, _, series) in fired.iter().filter(missing) {
                opened.push(format!(
                    "root {root} form {form}: {row} at round {round} on {series}"
                ));
            }
        }
    }
    assert!(opened.is_empty(), "{}", opened.join("\n"));
}
