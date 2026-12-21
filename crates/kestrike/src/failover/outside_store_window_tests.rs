//! The cases model one tenure's serving window during shard-record read failures on the record and Report bases.

use crate::failover::bounds::Bounds;
use crate::failover::evidence::Pair;
use crate::failover::evidence_tests::pair;
use crate::failover::serving::{
    Denial, Event, Machine, Operation, OwnReport, Readiness, State, Token,
};
use crate::failover::withhold::Withhold;
use crate::storage::volume_fixture::{BUFFER, device_with};
use crate::storage::{Basis, Disk, Fenced, next_session};

const MS: u64 = 1_000;
const S: u64 = 1_000_000;
const LEAD: u64 = 20 * S;
const TAIL: u64 = 30 * S;

#[derive(Debug, Clone, Copy)]
struct Set {
    name: &'static str,
    window: u64,
    report_deadline: u64,
    report_period: u64,
    clock_error: u64,
    view: u64,
    listing: u64,
    store_deadline: u64,
    listing_deadline: u64,
    latency: u64,
    periods: bool,
}

const SETS: [Set; 4] = [
    Set {
        name: "host-config-test",
        window: 10 * S,
        report_deadline: 100 * MS,
        report_period: 90 * MS,
        clock_error: MS,
        view: 50 * MS,
        listing: S,
        store_deadline: 5 * MS,
        listing_deadline: 6 * MS,
        latency: 2 * MS,
        periods: true,
    },
    Set {
        name: "view-1s",
        window: 10 * S,
        report_deadline: 100 * MS,
        report_period: 500 * MS,
        clock_error: MS,
        view: S,
        listing: 5 * S,
        store_deadline: 300 * MS,
        listing_deadline: 300 * MS,
        latency: 10 * MS,
        periods: true,
    },
    Set {
        name: "view-ceiling",
        window: 7 * S,
        report_deadline: S,
        report_period: 2 * S,
        clock_error: MS,
        view: 2_500 * MS,
        listing: 10 * S,
        store_deadline: 800 * MS,
        listing_deadline: 800 * MS,
        latency: 20 * MS,
        periods: true,
    },
    Set {
        name: "soak-tenancy",
        window: 10 * S,
        report_deadline: 10,
        report_period: 100 * MS,
        clock_error: 0,
        view: 100 * MS,
        listing: 0,
        store_deadline: 5 * MS,
        listing_deadline: 0,
        latency: MS,
        periods: false,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fail {
    /// The store answers unavailable after an answered view's round trip.
    Fast,
    /// Both reads of the view end at the store deadline.
    Deadline,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Schedule {
    /// Every view sent in `[LEAD, LEAD + span)` fails, on every host of the zone.
    Outage { span: u64, fail: Fail },
    /// The first `views` views sent from `LEAD` on fail, on every host of the zone.
    Run { views: u64, fail: Fail },
    /// Every view of this host sent in `[LEAD, LEAD + span)` fails while a peer's reads are answered.
    Partition { span: u64 },
    /// Each view fails with probability `ppm` in a million while a peer's reads are answered.
    Random { ppm: u64, seed: u64, span: u64 },
    /// Every view is answered after nine tenths of both reads' deadlines.
    Slow { span: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// The record basis as the tree steps it.
    Closed,
    /// The record basis with a failed read kept out of the window.
    Kept,
    /// The Report basis.
    Report,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Tally {
    offers: u64,
    admitted: u64,
    refused: u64,
    withheld: u64,
    views: u64,
    failed: u64,
    dark_runs: u64,
    longest_dark: u64,
    first_dark: Option<u64>,
    last_dark_end: Option<u64>,
}

fn own() -> Pair {
    pair(2, 4, 2)
}

fn bounds(set: &Set) -> Bounds {
    Bounds::new(
        8,
        1,
        set.window,
        set.report_deadline,
        set.report_period,
        set.clock_error,
    )
    .expect("bounds the serving core admits")
}

fn record() -> Fenced {
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(own(), crate::failover::records::Reach::Instance);
    let reach = disk
        .single_reach()
        .expect("premise: the disk states single reach");
    Fenced::single_reach(&reach, own()).expect("premise: the statement names own()")
}

fn serving(set: &Set, rule: Rule) -> (Machine, Token) {
    let mut machine = Machine::issued(bounds(set), &next_session(), own());
    let token = machine.token().expect("an issued machine holds its token");
    let fenced = match rule {
        Rule::Closed | Rule::Kept => record(),
        Rule::Report => Fenced::assumed_for(own()),
    };
    machine.cross_boundary(&fenced);
    machine.step(Event::Readiness(Readiness::ReadReady { token }));
    assert_eq!(machine.state(), State::Serving, "premise: read readiness");
    let basis = match rule {
        Rule::Closed | Rule::Kept => Basis::Record,
        Rule::Report => Basis::Report,
    };
    assert_eq!(machine.basis(), Some(basis), "premise: the basis");
    (machine, token)
}

fn draw(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

impl Schedule {
    fn span(self) -> u64 {
        match self {
            Self::Outage { span, .. }
            | Self::Partition { span }
            | Self::Random { span, .. }
            | Self::Slow { span } => span,
            Self::Run { .. } => 0,
        }
    }

    /// On zone-wide schedules, each answered host read sets the peer's latest read timestamp to `sent_at`.
    fn zone_wide(self) -> bool {
        matches!(self, Self::Outage { .. } | Self::Run { .. })
    }

    fn name(self) -> String {
        match self {
            Self::Outage { span, fail } => format!("outage-{}s-{fail:?}", span / S),
            Self::Run { views, fail } => format!("run-{views}-{fail:?}"),
            Self::Partition { span } => format!("partition-{}s", span / S),
            Self::Random { ppm, seed, span } => format!("random-{ppm}ppm-seed{seed}-{}s", span / S),
            Self::Slow { span } => format!("slow-{}s", span / S),
        }
    }
}

fn round(set: &Set, fail: Option<Fail>, slow: bool) -> u64 {
    match fail {
        Some(Fail::Deadline) => 2 * set.store_deadline,
        Some(Fail::Fast) => set.latency,
        None if slow => 2 * set.store_deadline * 9 / 10,
        None => set.latency,
    }
}

fn drive(set: &Set, schedule: Schedule, rule: Rule) -> Tally {
    let (mut machine, token) = serving(set, rule);
    let mut beside = Withhold::default();
    let mut tally = Tally::default();
    let mut outstanding: Option<(u64, u64, bool)> = None;
    let (mut view_at, mut report_at) = (0, 0);
    let mut left = match schedule {
        Schedule::Run { views, .. } => views,
        _ => 0,
    };
    let mut random = match schedule {
        Schedule::Random { seed, .. } => seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
        _ => 1,
    };
    let mut dark: Option<u64> = None;
    let mut end = LEAD + schedule.span() + TAIL;
    let mut now = 0;
    while now < end {
        if let Some((sent_at, done_at, failed)) = outstanding
            && done_at <= now
        {
            outstanding = None;
            match (failed, rule) {
                (false, _) => {
                    machine.step(Event::Refresh { at: sent_at });
                    beside.refresh(sent_at);
                    if schedule.zone_wide() {
                        machine.step(Event::Peer {
                            read_at: Some(sent_at),
                        });
                        beside.peer(Some(sent_at));
                    }
                }
                (true, Rule::Kept) => beside.failed(sent_at),
                (true, Rule::Closed | Rule::Report) => {
                    machine.step(Event::ReadFailed { sent_at });
                }
            }
        }
        let inside = now >= LEAD && now < LEAD + schedule.span();
        if outstanding.is_none() && now >= view_at {
            let fail = match schedule {
                Schedule::Outage { fail, .. } => inside.then_some(fail),
                Schedule::Run { fail, .. } if now >= LEAD && left > 0 => {
                    left -= 1;
                    end = end.max(now + set.view.max(round(set, Some(fail), false)) + TAIL);
                    Some(fail)
                }
                Schedule::Run { .. } | Schedule::Slow { .. } => None,
                Schedule::Partition { .. } => inside.then_some(Fail::Fast),
                Schedule::Random { ppm, .. } => {
                    (inside && draw(&mut random) % 1_000_000 < ppm).then_some(Fail::Fast)
                }
            };
            let slow = matches!(schedule, Schedule::Slow { .. }) && inside;
            outstanding = Some((now, now + round(set, fail, slow), fail.is_some()));
            view_at = now + set.view;
            tally.views += 1;
            tally.failed += u64::from(fail.is_some());
        }
        if rule == Rule::Report && now >= report_at {
            machine.step(Event::OwnHolder(OwnReport {
                pair: own(),
                lineage: 1,
                submitted_at: now,
                certified_at: now,
            }));
            report_at = now + set.report_period;
        }
        if !schedule.zone_wide() {
            machine.step(Event::Peer { read_at: Some(now) });
            beside.peer(Some(now));
        }
        if now >= LEAD / 2 {
            let answer = match machine.admit_at(Operation::Get, token, now) {
                Ok(_) if rule == Rule::Kept && beside.withholds(now) => Err(Denial::Withheld),
                answer => answer,
            };
            tally.offers += 1;
            match answer {
                Ok(_) => tally.admitted += 1,
                Err(Denial::Withheld) => tally.withheld += 1,
                Err(Denial::WindowExpired | Denial::WindowNotStarted) => tally.refused += 1,
                Err(denial) => panic!("{denial:?} at {now}"),
            }
            match (answer.is_ok(), dark) {
                (false, None) => {
                    dark = Some(now);
                    tally.dark_runs += 1;
                    tally.first_dark.get_or_insert(now);
                }
                (true, Some(since)) => {
                    tally.longest_dark = tally.longest_dark.max(now - since);
                    tally.last_dark_end = Some(now);
                    dark = None;
                }
                _ => {}
            }
        }
        now += MS;
    }
    if let Some(since) = dark {
        tally.longest_dark = tally.longest_dark.max(end - since);
    }
    tally
}

fn row(set: &Set, schedule: Schedule, rule: Rule) -> Tally {
    let tally = drive(set, schedule, rule);
    assert_eq!(
        tally.offers,
        tally.admitted + tally.refused + tally.withheld,
        "every offer is counted once"
    );
    println!(
        "ROW set={} schedule={} rule={rule:?} offers_ms={} admitted_ms={} refused_ms={} withheld_ms={} views={} \
         failed={} dark_runs={} longest_dark_ms={} first_dark_ms_behind_lead={} last_dark_end_ms_behind_lead={}",
        set.name,
        schedule.name(),
        tally.offers,
        tally.admitted,
        tally.refused,
        tally.withheld,
        tally.views,
        tally.failed,
        tally.dark_runs,
        tally.longest_dark / MS,
        tally
            .first_dark
            .map_or(-1, |at| (at as i64 - LEAD as i64) / MS as i64),
        tally
            .last_dark_end
            .map_or(-1, |at| (at as i64 - LEAD as i64) / MS as i64),
    );
    tally
}

fn rules(set: &Set, schedule: Schedule) -> [Tally; 3] {
    [Rule::Closed, Rule::Kept, Rule::Report].map(|rule| row(set, schedule, rule))
}

#[test]
fn outside_probe_each_set_passes_the_bounds_and_the_duties_periods() {
    for set in &SETS {
        let bounds = bounds(set);
        if set.periods {
            let periods = crate::host::duties::Periods::new(
                &bounds,
                set.view,
                set.listing,
                (set.store_deadline, set.listing_deadline),
            );
            assert!(periods.is_ok(), "{}: {periods:?}", set.name);
        }
        assert!(
            set.view + 2 * set.store_deadline < set.window,
            "{}",
            set.name
        );
    }
}

#[test]
fn outside_probe_a_zone_wide_outage_stops_the_record_basis_and_leaves_the_report_basis_serving() {
    for set in &SETS {
        for span in [60 * S, 600 * S] {
            for fail in [Fail::Fast, Fail::Deadline] {
                let schedule = Schedule::Outage { span, fail };
                let [closed, kept, report] = rules(set, schedule);
                let slack = set.view + 2 * set.store_deadline + set.latency;
                assert_eq!(
                    (report.refused, report.withheld, report.dark_runs),
                    (0, 0, 0),
                    "{}: the Report basis admits every GET through the outage",
                    set.name
                );
                assert_eq!(closed.dark_runs, 1, "{}", set.name);
                assert!(
                    closed.refused * MS + slack >= span && closed.refused * MS <= span + slack,
                    "{}: the record basis is dark for the outage: {closed:?}",
                    set.name
                );
                let lapse = span - set.window;
                assert!(
                    kept.refused * MS + slack >= lapse && kept.refused * MS <= lapse + slack,
                    "{}: a kept window is dark for the outage less the window: {kept:?}",
                    set.name
                );
            }
        }
    }
}

#[test]
fn outside_probe_a_run_of_failed_reads_costs_the_record_basis_its_length() {
    for set in &SETS {
        for fail in [Fail::Fast, Fail::Deadline] {
            for views in [1, 2, 5, 20] {
                let schedule = Schedule::Run { views, fail };
                let [closed, kept, report] = rules(set, schedule);
                assert_eq!((report.refused, report.withheld), (0, 0), "{}", set.name);
                assert!(closed.refused > 0, "{}: {closed:?}", set.name);
                let failing = views * set.view.max(round(set, Some(fail), false));
                if failing + set.view + set.latency < set.window {
                    assert_eq!(
                        (kept.refused, kept.withheld),
                        (0, 0),
                        "{}: a run shorter than the window costs a kept window nothing",
                        set.name
                    );
                }
            }
        }
    }
}

fn random_span() -> u64 {
    std::env::var("OUTSIDE_RANDOM_SPAN_S")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .unwrap_or(600)
        * S
}

#[test]
fn outside_probe_reads_that_fail_at_random_cost_the_record_basis_their_share_of_the_clock() {
    let span = random_span();
    for set in &SETS {
        for ppm in [1_000, 10_000, 100_000, 500_000] {
            for seed in 1..=5 {
                let schedule = Schedule::Random { ppm, seed, span };
                let [closed, kept, report] = rules(set, schedule);
                assert_eq!(closed.failed, kept.failed, "one schedule for both rules");
                assert_eq!(closed.failed, report.failed, "one schedule for both bases");
                assert!(kept.refused <= closed.refused, "{}: {kept:?}", set.name);
                assert_eq!(report.refused, 0, "{}: {report:?}", set.name);
                if closed.failed > 0 {
                    assert!(closed.refused > 0, "{}: {closed:?}", set.name);
                }
            }
        }
    }
}

#[test]
fn outside_probe_a_host_cut_from_the_store_stops_on_either_basis() {
    for set in &SETS {
        let schedule = Schedule::Partition { span: 60 * S };
        let [closed, kept, report] = rules(set, schedule);
        assert!(closed.refused > 0, "{}: {closed:?}", set.name);
        assert!(kept.refused + kept.withheld > 0, "{}: {kept:?}", set.name);
        assert!(report.withheld > 0, "{}: {report:?}", set.name);
        assert_eq!(report.refused, 0, "{}: {report:?}", set.name);
    }
}

#[test]
fn outside_probe_a_store_that_answers_inside_its_deadline_costs_neither_basis_a_get() {
    for set in &SETS {
        let schedule = Schedule::Slow { span: 120 * S };
        for tally in rules(set, schedule) {
            assert_eq!(
                (tally.refused, tally.withheld),
                (0, 0),
                "{}: {tally:?}",
                set.name
            );
        }
    }
}
