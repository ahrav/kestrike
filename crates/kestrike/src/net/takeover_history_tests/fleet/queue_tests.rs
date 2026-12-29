//! Alarm firings of deploy waves and planned handoffs over each run's sealed records, at the fleet's five statuses
//! per report period and at one status per report period.

use super::super::ROUND_US;
use super::handoff_faults::HandoffFault;
use super::hosts::{REPORT_ROUNDS, WaveCase};
use super::*;
use crate::failover::report::alarm_tests::{Fired, Input, catalog};

struct Seen {
    restarts: usize,
    alarms: Verdict,
    /// True when the last accepted status for any (writer host, zone) pair reports a `halted` gate.
    halted: bool,
    /// The receive round of the last accepted status.
    last: u64,
    /// The firings over every record, then over the records [`alarms::thinned`] keeps for each phase.
    forms: Vec<Vec<Fired>>,
}

impl Seen {
    fn count(&self, form: usize, row: &str) -> usize {
        let of = |fired: &&Fired| fired.row == row;
        self.forms[form].iter().filter(of).count()
    }

    fn pages(&self, form: usize) -> Vec<&Fired> {
        let page = |fired: &&Fired| fired.severity == "page";
        let mut pages: Vec<&Fired> = self.forms[form].iter().filter(page).collect();
        pages.sort_by_key(|fired| (fired.at_us / ROUND_US, fired.row.clone()));
        pages
    }
}

fn seen(config: &Config) -> Seen {
    let report = run_shared(config).expect("a run inside the limits");
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "{:?}", config.scenario);
    let mut gates = std::collections::BTreeMap::new();
    let mut last = 0;
    for input in &inputs {
        let Input::Record {
            at_us,
            source: "status",
            view,
        } = input
        else {
            continue;
        };
        last = at_us / ROUND_US;
        for zone in view["zones"].as_array().into_iter().flatten() {
            let key = (view["writer"]["host"].to_string(), zone["zone"].to_string());
            gates.insert(key, zone["gate"]["state"] == "halted");
        }
    }
    let shipped = catalog();
    let mut forms = vec![alarms::fired(&shipped, &inputs)];
    for phase in (0..REPORT_ROUNDS).step_by(reconcile::TICK_ROUNDS as usize) {
        forms.push(alarms::fired(&shipped, &alarms::thinned(&inputs, phase)));
    }
    Seen {
        restarts: report.waves.admitted.len(),
        alarms: report.alarms(),
        halted: gates.values().any(|halted| *halted),
        last,
        forms,
    }
}

fn root_1() -> Vec<Config> {
    let mut runs = vec![Config::wave(1), Config::wave_wide(1)];
    for case in [
        WaveCase::Apart,
        WaveCase::Unenrolled,
        WaveCase::Refused,
        WaveCase::Retried,
    ] {
        runs.push(Config::wave_case(1, case));
    }
    runs.push(Config::planned_handoff(1));
    runs.push(Config::planned_handoff_ended(1));
    for fault in HandoffFault::all() {
        runs.push(Config::handoff_fault(1, fault));
    }
    runs
}

fn healthy() -> Vec<Config> {
    let both = |root| [Config::wave(root), Config::planned_handoff(root)];
    [1, 2, 3].into_iter().flat_map(both).collect()
}

#[test]
fn a_done_wave_pages_nobody_and_tickets_shard_silent_at_the_fleet_cadence_alone() {
    for root in [1, 2, 3] {
        let seen = seen(&Config::wave(root));
        assert!(!seen.halted, "root {root}");
        assert_eq!(seen.restarts, 6, "root {root}");
        for form in 0..seen.forms.len() {
            assert!(seen.pages(form).is_empty(), "root {root} form {form}");
            let each = if form == 0 { seen.restarts } else { 0 };
            let silent = seen.count(form, "shard-silent");
            assert_eq!(silent, each, "root {root} form {form}");
        }
    }
    let done = [
        Config::wave_wide(1),
        Config::wave_case(1, WaveCase::Apart),
        Config::wave_case(1, WaveCase::Unenrolled),
        Config::wave_case(1, WaveCase::Retried),
    ];
    for config in done {
        let seen = seen(&config);
        assert!(!seen.halted, "{:?}", config.scenario);
        for form in 0..seen.forms.len() {
            let pages = seen.pages(form);
            assert!(pages.is_empty(), "{:?} form {form}", config.scenario);
        }
    }
}

#[test]
fn a_halted_gate_pages_wave_halted_and_the_refused_wave_pages_hold_device_first() {
    for root in [1, 2, 3] {
        let seen = seen(&Config::wave_case(root, WaveCase::Refused));
        assert!(seen.halted, "root {root}");
        for form in 0..seen.forms.len() {
            let pages = seen.pages(form);
            assert_eq!(pages.len(), 4, "root {root} form {form}");
            assert_eq!(pages[0].row, "hold-device", "root {root} form {form}");
            assert_eq!(seen.count(form, "wave-halted"), 1, "root {root}");
            assert_eq!(seen.count(form, "moved-unserved"), 1, "root {root}");
        }
    }
    for config in root_1() {
        let run = config.scenario;
        let seen = seen(&config);
        let page = |fired: &&Fired| fired.row == "wave-halted";
        let at = seen.forms[0].iter().find(page);
        let at = at.map(|fired| fired.at_us / ROUND_US);
        assert_eq!(at.is_some(), seen.halted, "{run:?}");
        for form in 1..seen.forms.len() {
            let phase = (form as u64 - 1) * reconcile::TICK_ROUNDS;
            let kept = seen.last - (seen.last + REPORT_ROUNDS - phase) % REPORT_ROUNDS;
            let paged = seen.count(form, "wave-halted") > 0;
            let ended = at.is_some_and(|at| at > kept);
            assert!(paged == seen.halted || ended, "{run:?} form {form}");
        }
    }
}

#[test]
fn a_healthy_wave_and_a_released_handoff_fire_their_stated_rows_on_three_roots() {
    for config in healthy() {
        let (run, root) = (config.scenario, config.root);
        let seen = seen(&config);
        assert!(!seen.halted, "{run:?} root {root}");
        assert_eq!(seen.alarms, Verdict::Pass, "{run:?} root {root}");
        let missing = match (run, root) {
            (Scenario::Wave { .. }, 1) => 4,
            (Scenario::Wave { .. }, _) => 5,
            (_, 1) => 1,
            _ => 0,
        };
        let fired = seen.count(0, "producer-missing");
        assert_eq!(fired, missing, "{run:?} root {root}");
    }
}

#[test]
fn a_healthy_wave_and_a_released_handoff_fire_their_thin_rows_in_each_phase_of_the_report_period() {
    for config in healthy() {
        let (run, root) = (config.scenario, config.root);
        let alarms::Expected::Rows(stated) = alarms::expected_thin(&config) else {
            panic!("{run:?} root {root} states its thin set");
        };
        let seen = seen(&config);
        assert_eq!(seen.forms.len(), 6, "the fleet's cadence and five phases");
        for form in 1..seen.forms.len() {
            let fired = alarms::rows(&seen.forms[form]);
            let held = alarms::held(&fired, stated, false);
            assert_eq!(held, Verdict::Pass, "{run:?} root {root} form {form}");
        }
    }
}
