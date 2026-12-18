//! The supervised restart under the fleet (P10, P11, P4): a killed owner's next incarnation starts with the next
//! number once the hand-over of its final status is over, the two planted controls that fail the Starting-order
//! oracle each by its own rule, the oracle's own cases over an edited log, a hand-over the cell refuses on every
//! try, which is abandoned ahead of the next start, the case that holds ONE-CORE-A-VOLUME: an end and a final
//! status of one volume leave the core and the keeper of another volume on the same host as they stood, and the
//! agent's read of the later publication of a final status and its successor's. Every
//! run is virtual time on one thread over device doubles.

use super::super::tests::passing;
use super::super::*;
use super::*;
use crate::host::supervise::State;

/// H0, the owner of the killed shard.
const H0: u64 = 1001;

/// The entries of the killed shard's log that are its owner's.
fn killed_log(report: &Report) -> Vec<Supervised> {
    let shard = &report.shards[KILLED];
    of_host(&shard.supervised, shard.owner).copied().collect()
}

/// `supervised-kill` on roots 1, 2 and 3, on the fast tier, each run replayed from its recording to an equal
/// report. H0 serves s1. The kill drops that tenure with no quiesce; H0's supervisor for s1 reads the end under
/// no label, hands the final status the tenure left over to the volume's cell, and only then does its core start
/// the next incarnation, with a greater number and no exit label. Each incarnation publishes `Starting` with no
/// request for the shard's record or the volume's and no reservation command ahead of it, and its role read and
/// sequence then issue such requests, so the two counts the oracle reads count. The rerun restarts s1 on H0 and
/// sweeps its retained set: on root 1 at attempt 6, behind the boot's attempt 5. No standby takes a shard over,
/// and the supervisors of H0's two other volumes hold their boot runs alone.
#[test]
fn a_killed_owner_restarts_with_the_next_incarnation_behind_the_hand_over_of_its_final_status() {
    for root in 1..=3 {
        let config = Config::supervised_kill(root);
        let report = passing(&config);
        assert_eq!(replay(&config, &report.recording()).as_ref(), Ok(&report));
        assert_eq!(hosts::expected(&report), Verdict::Pass);
        assert_eq!(report.takeovers, 0);
        assert!(report.hosts.takeovers.is_empty());
        let s1 = &report.shards[KILLED];
        let owners: Vec<u64> = (s1.activated.iter()).map(|(_, host)| host.get()).collect();
        assert_eq!(owners, [H0, H0], "root {root}");
        let swept: Vec<(bool, bool)> = (s1.recoveries.iter())
            .map(|recovery| (recovery.after_crash, recovery.sweep.is_some()))
            .collect();
        assert_eq!(swept, [(false, true), (true, true)]);
        let log = killed_log(&report);
        let [
            Supervised::Start {
                incarnation: boot,
                ended: None,
                ..
            },
            Supervised::Starting {
                run: announced,
                phase: Phase::Starting,
                ended: None,
                requests: 0,
                commands: 0,
                ..
            },
            Supervised::Recovered {
                run: booted,
                requests: first_read,
                ..
            },
            Supervised::End {
                incarnation: killed,
                label: None,
                unpublished: true,
                ..
            },
            Supervised::HandedOver {
                incarnation: handed,
                published: true,
                ..
            },
            Supervised::Start {
                incarnation: next,
                ended: None,
                ..
            },
            Supervised::Starting {
                run: rerun,
                phase: Phase::Starting,
                ended: None,
                requests: 0,
                commands: 0,
                ..
            },
            Supervised::Recovered {
                run: recovered,
                requests: second_read,
                commands: fenced,
                ..
            },
        ] = log[..]
        else {
            panic!("root {root}: {log:?}");
        };
        assert_eq!(
            (announced.1, booted, killed, handed),
            (boot, announced, boot, boot)
        );
        assert!(next > boot, "{next:?} follows {boot:?}");
        assert_eq!((rerun.1, recovered), (next, rerun));
        assert_eq!(
            announced.0, rerun.0,
            "the process keeps its id across its rerun"
        );
        // The role read reads the volume's record and the shard's, so each incarnation's count stands at two
        // or more once it recovered, and the restart's sequence fenced its device.
        assert!(first_read >= 2 && second_read >= 2, "root {root}: {log:?}");
        assert!(fenced > 0, "root {root}: {log:?}");
        // H0 owns s2 and s3 beside the killed s1: each of their supervisors started its boot run and read no end.
        for at in [1, 2] {
            let shard = &report.shards[at];
            assert_eq!(shard.owner.get(), H0);
            let own: Vec<&Supervised> = of_host(&shard.supervised, shard.owner).collect();
            assert!(
                matches!(
                    own[..],
                    [
                        Supervised::Start { .. },
                        Supervised::Starting { .. },
                        Supervised::Recovered { .. }
                    ]
                ),
                "{own:?}"
            );
        }
    }
    let report = passing(&Config::supervised_kill(1));
    let tenures: Vec<(u64, u64)> = (report.shards[KILLED].activated.iter())
        .map(|(tenure, host)| (tenure.a, host.get()))
        .collect();
    assert_eq!(tenures, [(10, H0), (12, H0)]);
}

/// The run of `supervised-kill` on root 1 under `plant` at the killed cell, which the plant changed.
fn planted(plant: Plant) -> Report {
    let config = Config::supervised_kill(1).hostile(plant, KILLED as u32);
    let report = run(&config).expect("a run inside the limits");
    assert!(report.planted, "{plant:?} changed the run");
    report
}

/// Asserts that `report` fails by `rule` at the killed shard on H0, and by that rule alone: the Starting-order
/// oracle names the rule, the credit is that failure, every verdict the scenario judges passes, and no verdict
/// fails ([`Report::failures`]). The credit returns the oracle's failure ahead of a failed verdict, and the kill
/// scenario judges neither the settle verdict nor the census cap, so a run may leave either undecided here; one
/// that fails either broke a second rule, less the settle failure a failed prober premise excuses. The oracle
/// names the first rule a log breaks, so each control also repairs its planted entries and requires that the
/// oracle then passes the log.
fn fails_by(report: &Report, rule: &'static str) {
    let Some(Verdict::Fail(failed, at)) = starting_order(report) else {
        panic!("the oracle passes: {}", report.summary());
    };
    assert_eq!(failed, rule, "{at}");
    assert!(at.starts_with("shard 1 host 1001: "), "{at}");
    assert_eq!(report.credit().rule(), Some(rule), "{}", report.summary());
    for (name, verdict) in report.verdicts.named() {
        if report.config.scenario.judges(name) {
            assert_eq!(*verdict, Verdict::Pass, "{name}");
        }
    }
    let beside: Vec<&Verdict> = report.failures().collect();
    assert!(
        beside.is_empty(),
        "a verdict fails beside the rule: {beside:?}"
    );
}

/// Control: under [`Plant::EarlyStart`] the supervisor of the killed owner leaves the hand-over of the final
/// status open across the next start, so the successor's `Starting` status stands inside it. The run fails
/// "hand-over precedes Starting", and that rule alone: the same log with the hand-over's close moved ahead of
/// the successor's start passes the oracle. The witness of a final status handed over ahead of the next
/// `Starting` status is missing. The legal run of the same root passes the oracle.
#[test]
fn control_a_successor_that_starts_inside_its_predecessor_s_hand_over_fails_hand_over_precedes_starting()
 {
    assert_eq!(HAND_OVER_FIRST, "hand-over precedes Starting");
    let report = planted(Plant::EarlyStart);
    fails_by(&report, HAND_OVER_FIRST);
    let log = killed_log(&report);
    let starting = |entry: &Supervised| matches!(entry, Supervised::Starting { .. });
    let closed = |entry: &Supervised| matches!(entry, Supervised::HandedOver { .. });
    let second = log.iter().rposition(starting);
    assert!(second < log.iter().position(closed), "{log:?}");
    assert!(kill_witnesses(&report).contains(&(false, FINAL_HANDED_OVER)));
    let repaired = edited(&report, |log| {
        let handed = log.remove(log.iter().position(closed).expect("the close"));
        let ended = |entry: &Supervised| matches!(entry, Supervised::End { .. });
        let behind = log.iter().position(ended).expect("the kill's end") + 1;
        log.insert(behind, handed);
    });
    assert_eq!(repaired, None);
    assert_eq!(starting_order(&passing(&Config::supervised_kill(1))), None);
}

/// The text of the assertion [`fails_by`] fails `report` with, or `None` where it holds the report to `rule`.
fn refused_by(report: &Report, rule: &'static str) -> Option<String> {
    let check = std::panic::AssertUnwindSafe(|| fails_by(report, rule));
    let unwound = std::panic::catch_unwind(check).err()?;
    let text = unwound.downcast_ref::<String>().cloned();
    Some(text.expect("the assertion's text"))
}

/// The controls hold a planted run to its rule alone, over every failed verdict ([`Report::failures`]). The run
/// under [`Plant::EarlyStart`] on root 1 passes the check as it ran, with its settle verdict and its census cap
/// set unrun, and with its settle verdict failed under [`oracles::UNSETTLED`] in a report whose prober premise
/// failed, the one failed verdict the credit does not read. The same settle failure in a report whose premise
/// held is refused, and so is a failed census cap. Neither of those two edits moves what the check read before
/// it: the oracle's rule, the credit, which returns the oracle's failure first, and the verdicts the kill
/// scenario judges, which are neither of the two.
#[test]
fn a_planted_kill_run_with_a_failed_verdict_beside_its_rule_is_refused_as_that_rule_alone() {
    let report = planted(Plant::EarlyStart);
    assert_eq!(refused_by(&report, HAND_OVER_FIRST), None);
    for name in ["settle or blocker", "census cap"] {
        assert!(!report.config.scenario.judges(name), "{name}");
    }
    let mut undecided = report.clone();
    undecided.verdicts.settles = Verdict::Unrun(oracles::NO_SETTLE);
    undecided.verdicts.census = Some(Verdict::Unrun(oracles::NO_RESERVATION));
    assert_eq!(refused_by(&undecided, HAND_OVER_FIRST), None);
    let unsettled = Verdict::Fail(oracles::UNSETTLED, "shard 1".into());
    let mut excused = report.clone();
    excused.verdicts.settles = unsettled.clone();
    excused.recon.premise_failed = true;
    assert_eq!(refused_by(&excused, HAND_OVER_FIRST), None);
    let mut held = excused.clone();
    held.recon.premise_failed = false;
    let capped = Verdict::Fail(oracles::OVER_CAP, "zone 1".into());
    let mut over = report.clone();
    over.verdicts.census = Some(capped.clone());
    for (edited, failed) in [(held, unsettled), (over, capped)] {
        assert_eq!(starting_order(&edited), starting_order(&report));
        assert_eq!(edited.credit(), report.credit());
        let text = format!("a verdict fails beside the rule: {:?}", [&failed]);
        assert_eq!(refused_by(&edited, HAND_OVER_FIRST), Some(text));
    }
}

/// Control: under [`Plant::ReusedIncarnation`] the rerun of the killed owner publishes with its predecessor's
/// number. The log's start entry keeps the number the core gave the rerun, a greater one, so the rerun's
/// `Starting` status carries neither a greater number than the status ahead of it nor its start's. The run
/// fails "incarnations increase" at that status, and that rule alone: the same log with the number its start
/// gave on the rerun's statuses passes the oracle. The witness of a restart under a greater incarnation is
/// missing.
#[test]
fn control_a_rerun_that_keeps_its_predecessor_s_incarnation_fails_incarnations_increase() {
    assert_eq!(INCARNATIONS_INCREASE, "incarnations increase");
    let report = planted(Plant::ReusedIncarnation);
    fails_by(&report, INCARNATIONS_INCREASE);
    let runs: Vec<Run> = (killed_log(&report).iter())
        .filter_map(|entry| match entry {
            Supervised::Starting { run, .. } => Some(*run),
            _ => None,
        })
        .collect();
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[0], runs[1], "the rerun kept its predecessor's run");
    let starts: Vec<crate::host::link::Incarnation> = (killed_log(&report).iter())
        .filter_map(|entry| match entry {
            Supervised::Start { incarnation, .. } => Some(*incarnation),
            _ => None,
        })
        .collect();
    let [boot, granted] = starts[..] else {
        panic!("two starts: {starts:?}");
    };
    assert_eq!(boot, runs[0].1);
    assert!(
        granted > boot,
        "the log keeps the core's number: {starts:?}"
    );
    let named = failed(&report, |_| ()).expect("the planted log fails").1;
    assert!(named.contains(" follows "), "{named}");
    assert!(
        !named.contains("start"),
        "the status breaks the rule: {named}"
    );
    assert!(kill_witnesses(&report).contains(&(false, SUPERVISED_RESTART)));
    let repaired = edited(&report, |log| {
        let own = |entry: &Supervised| entry.host().get() == H0;
        let rerun = |entry: &Supervised| own(entry) && matches!(entry, Supervised::Start { .. });
        let from = log.iter().rposition(rerun).expect("the rerun's start");
        for entry in log[from..].iter_mut().filter(|entry| own(entry)) {
            if let Supervised::Starting { run, .. } | Supervised::Recovered { run, .. } = entry {
                run.1 = granted;
            }
        }
    });
    assert_eq!(repaired, None);
}

/// The supervision log keeps the incarnations the core gave, and not the numbers the fleet's statuses carry, on
/// a seeded fleet under [`Plant::ReusedIncarnation`]. H0's supervisor for s1 starts two children. The plant
/// makes the second publish as the first did, and the core gave it a greater number: the second start's entry
/// and the second end's entry carry the core's number, the one the keeper's end names, while the run the fleet
/// stamps on the child's statuses is the first child's. A stamp that differs from the core's grant therefore
/// meets the grant in the log, where the oracle holds each `Starting` status to its start.
#[test]
fn the_log_s_start_and_end_entries_carry_the_incarnation_the_core_gave_and_not_the_stamp() {
    let config = Config::supervised_kill(1).hostile(Plant::ReusedIncarnation, KILLED as u32);
    let fleet = hosted(&config);
    let host = fleet.topology.members[0].host;
    let granted = || fleet.supervisors.borrow()[&(0, KILLED)].core.last();
    let logged = fleet.cells[KILLED].supervised.borrow().len();
    let first = fleet.start_run(0, KILLED);
    let boot = granted().expect("the first start's number");
    assert_eq!(first.1, boot);
    let second = fleet.start_run(0, KILLED);
    let next = granted().expect("the second start's number");
    assert!(next > boot, "{next:?} follows {boot:?}");
    assert_eq!(
        second.1, boot,
        "the planted child publishes as the first did"
    );
    fleet.end_child(0, KILLED, None);
    let entry = |incarnation| {
        let start = Supervised::Start {
            host,
            incarnation,
            ended: None,
        };
        let end = Supervised::End {
            host,
            incarnation,
            label: None,
            unpublished: false,
        };
        [start, end]
    };
    let expected = [entry(boot), entry(next)].concat();
    assert_eq!(fleet.cells[KILLED].supervised.borrow()[logged..], expected);
}

/// The rule the Starting-order oracle fails `report` by once `edit` changed the killed shard's log.
fn edited(report: &Report, edit: impl FnOnce(&mut Vec<Supervised>)) -> Option<&'static str> {
    failed(report, edit).map(|(rule, _)| rule)
}

/// The rule the Starting-order oracle fails `report` by once `edit` changed the killed shard's log, with the
/// place and the entry that broke it.
fn failed(
    report: &Report,
    edit: impl FnOnce(&mut Vec<Supervised>),
) -> Option<(&'static str, String)> {
    let mut report = report.clone();
    edit(&mut report.shards[KILLED].supervised);
    match starting_order(&report)? {
        Verdict::Fail(rule, at) => Some((rule, at)),
        verdict => panic!("the oracle passes or fails: {verdict:?}"),
    }
}

/// The oracle's three rules, each over the legal log of root 1 with one edit: a recovery with no `Starting`
/// status of its run ahead of it, a `Starting` status that a store request or a reservation command of the
/// incarnation preceded, or one in another phase, fails "Starting precedes recovery"; a hand-over that
/// closes behind the successor's `Starting` status, or whose close names another incarnation, fails "hand-over
/// precedes Starting", while a close that abandoned its hand-over ends it as a published one does; and a second `Starting`
/// status of the first run, a `Starting` status under another number than its start gave, and a start under no
/// greater number than the start ahead of it fail "incarnations increase". The unedited log passes.
///
/// Each clause fails at the entry that breaks it. A first status in another phase, or behind a request or a
/// command, fails in a log that ends at it and in one that goes on with another incarnation's legal start. A
/// start inside an open hand-over fails where its `Starting` status follows the close and where it publishes
/// none, a `Starting` status inside one fails where its start stood ahead of the end, and so does an end that
/// opens a second hand-over. Each clause of "incarnations increase" has an edit that breaks it alone, read by
/// the entry the oracle names: a second start under one number, a second `Starting` status of one start, and a
/// `Starting` status above the number its start gave. A log of starts alone, as a host's waits leave one, passes
/// under increasing numbers and fails under a repeated or a lower one.
///
/// A `Starting` status and a recovery are the active child's. A recovery under the boot run behind the boot
/// child's end and the successor's start fails "Starting precedes recovery" at that recovery, where the end left
/// no final status and where it opened the kill's hand-over; and the boot child's `Starting` status behind that
/// child's end fails the rule at the status. Each of the three edits keeps the counts its legal entries carry.
#[test]
fn the_starting_order_oracle_fails_a_log_that_breaks_one_of_its_three_rules() {
    let report = passing(&Config::supervised_kill(1));
    assert_eq!(edited(&report, |_| ()), None);
    let place = |log: &[Supervised], nth: usize, of: fn(&Supervised) -> bool| {
        let found = log.iter().enumerate().filter(|(_, entry)| of(entry));
        found.map(|(at, _)| at).nth(nth).expect("an entry")
    };
    let own = |entry: &Supervised| entry.host().get() == H0;
    let starting =
        |entry: &Supervised| matches!(entry, Supervised::Starting { host, .. } if host.get() == H0);
    let closed = |entry: &Supervised| matches!(entry, Supervised::HandedOver { .. });
    let recovered = |entry: &Supervised| matches!(entry, Supervised::Recovered { host, .. } if host.get() == H0);
    let unannounced = edited(&report, |log| {
        log.remove(place(log, 0, starting));
    });
    assert_eq!(unannounced, Some(STARTING_FIRST));
    for behind in [
        (1, 0, Phase::Starting),
        (0, 1, Phase::Starting),
        (0, 0, Phase::Recovering),
    ] {
        // The status of the incarnation `nth` that the killed shard's owner started, as `behind` has it.
        let status = |log: &mut Vec<Supervised>, nth: usize| {
            let at = place(log, nth, starting);
            let Supervised::Starting {
                host, run, ended, ..
            } = log[at]
            else {
                unreachable!("a Starting entry");
            };
            log[at] = Supervised::Starting {
                host,
                run,
                phase: behind.2,
                ended,
                requests: behind.0,
                commands: behind.1,
            };
            at
        };
        let late = edited(&report, |log| {
            status(log, 1);
        });
        assert_eq!(late, Some(STARTING_FIRST), "{behind:?}");
        // The log ends at the status: no recovery follows it.
        let last = failed(&report, |log| {
            let at = status(log, 1);
            log.truncate(at + 1);
        });
        let (rule, what) = last.expect("a log that ends at the status fails");
        assert_eq!(rule, STARTING_FIRST, "{behind:?}: {what}");
        assert!(what.contains(" published "), "{behind:?}: {what}");
        // The boot incarnation's status, with its recovery gone: the log goes on with the kill's end and
        // the successor's legal start, status and recovery.
        let earlier = failed(&report, |log| {
            status(log, 0);
            log.remove(place(log, 0, recovered));
        });
        let (rule, what) = earlier.expect("a log that goes on with a legal start fails");
        assert_eq!(rule, STARTING_FIRST, "{behind:?}: {what}");
        assert!(what.contains(" published "), "{behind:?}: {what}");
    }
    let open = edited(&report, |log| {
        let handed = log.remove(place(log, 0, closed));
        log.push(handed);
    });
    assert_eq!(open, Some(HAND_OVER_FIRST));
    // The successor's start inside the open hand-over, with the close ahead of its `Starting` status, and
    // with no `Starting` status and no recovery of its own.
    let between = failed(&report, |log| {
        let handed = log.remove(place(log, 0, closed));
        log.insert(place(log, 1, starting), handed);
    });
    let (rule, what) = between.expect("a start inside an open hand-over fails");
    assert_eq!(rule, HAND_OVER_FIRST, "{what}");
    assert!(what.contains(" started inside the hand-over of "), "{what}");
    let silent = failed(&report, |log| {
        let handed = log.remove(place(log, 0, closed));
        log.remove(place(log, 1, recovered));
        log.remove(place(log, 1, starting));
        log.push(handed);
    });
    let (rule, what) = silent.expect("a start that publishes none fails inside an open hand-over");
    assert_eq!(rule, HAND_OVER_FIRST, "{what}");
    assert!(what.contains(" started inside the hand-over of "), "{what}");
    // The kill's end and its hand-over behind the successor's start: the `Starting` status stands inside it.
    let ended =
        |entry: &Supervised| matches!(entry, Supervised::End { host, .. } if host.get() == H0);
    let published = failed(&report, |log| {
        let handed = log.remove(place(log, 0, closed));
        let end = log.remove(place(log, 0, ended));
        let at = place(log, 1, starting);
        log.insert(at, end);
        log.push(handed);
    });
    let (rule, what) = published.expect("a Starting status inside an open hand-over fails");
    assert_eq!(rule, HAND_OVER_FIRST, "{what}");
    assert!(
        what.contains(" published Starting inside the hand-over of "),
        "{what}"
    );
    // A second end with a final status left, inside the hand-over the kill's end opened.
    let twice = failed(&report, |log| {
        let at = place(log, 0, ended);
        let Supervised::End {
            host,
            incarnation,
            label,
            ..
        } = log[at]
        else {
            unreachable!("an End entry");
        };
        let other = crate::host::link::Incarnation::new(incarnation.get() + 1);
        let second = Supervised::End {
            host,
            incarnation: other.expect("a number above zero"),
            label,
            unpublished: true,
        };
        log.insert(at + 1, second);
    });
    let (rule, what) = twice.expect("an end that opens a second hand-over fails");
    assert_eq!(rule, HAND_OVER_FIRST, "{what}");
    assert!(
        what.contains(" opened a hand-over inside the hand-over of "),
        "{what}"
    );
    // A close ends its hand-over whether or not the cell took the status, and a close that names another
    // incarnation ends none.
    let abandoned = edited(&report, |log| {
        let at = place(log, 0, closed);
        let Supervised::HandedOver { published, .. } = &mut log[at] else {
            unreachable!("a HandedOver entry");
        };
        *published = false;
    });
    assert_eq!(abandoned, None);
    let foreign = edited(&report, |log| {
        let at = place(log, 0, closed);
        let Supervised::HandedOver { incarnation, .. } = &mut log[at] else {
            unreachable!("a HandedOver entry");
        };
        let other = crate::host::link::Incarnation::new(incarnation.get() + 1);
        *incarnation = other.expect("a number above zero");
    });
    assert_eq!(foreign, Some(HAND_OVER_FIRST));
    // The successor's `Starting` status under its predecessor's: it carries no greater number than the status
    // ahead of it and not the number its start gave, and the oracle names the first of the two.
    let reused = failed(&report, |log| {
        let (first, second) = (place(log, 0, starting), place(log, 1, starting));
        log[second] = log[first];
    });
    let (rule, what) = reused.expect("a reused number fails");
    assert_eq!(rule, INCARNATIONS_INCREASE, "{what}");
    assert!(
        what.contains(" follows ") && !what.contains("start"),
        "{what}"
    );
    // A second `Starting` status of one start breaks that first clause alone: it carries its start's number.
    let again = failed(&report, |log| {
        let second = place(log, 1, starting);
        let status = log[second];
        log.insert(second + 1, status);
    });
    let (rule, what) = again.expect("a second Starting status of one start fails");
    assert_eq!(rule, INCARNATIONS_INCREASE, "{what}");
    assert!(
        what.contains(" follows ") && !what.contains("start"),
        "{what}"
    );
    // A rerun under a lower number than its predecessor's, and a recovery behind another run's `Starting` status.
    let lower = edited(&report, |log| {
        let (first, second) = (place(log, 0, starting), place(log, 1, starting));
        let (Supervised::Starting { run: boot, .. }, Supervised::Starting { run, .. }) =
            (log[first], &mut log[second])
        else {
            unreachable!("two Starting entries");
        };
        let below = boot
            .1
            .get()
            .checked_sub(1)
            .and_then(crate::host::link::Incarnation::new);
        run.1 = below.expect("a boot incarnation above one");
    });
    assert_eq!(lower, Some(INCARNATIONS_INCREASE));
    let another = edited(&report, |log| {
        let (first, second) = (place(log, 0, recovered), place(log, 1, recovered));
        let Supervised::Recovered { run: boot, .. } = log[first] else {
            unreachable!("a Recovered entry");
        };
        let Supervised::Recovered { run, .. } = &mut log[second] else {
            unreachable!("a Recovered entry");
        };
        *run = boot;
    });
    assert_eq!(another, Some(STARTING_FIRST));
    // A recovery under a child whose end the supervisor read, behind the start of the next child: the boot
    // child's `Starting` status, its end, the successor's start and a recovery under the boot run, with the
    // counts the legal entries carry. It fails at that recovery whether the end left no final status or opened
    // the kill's hand-over, which closed ahead of the successor's start.
    let announced = killed_log(&report)
        .into_iter()
        .find_map(|entry| match entry {
            Supervised::Starting { run, .. } => Some(run),
            _ => None,
        });
    let boot = announced.expect("the boot child's Starting status");
    for opens in [false, true] {
        let ended_child = failed(&report, |log| {
            log.remove(place(log, 0, recovered));
            if !opens {
                log.remove(place(log, 0, closed));
                let at = place(log, 0, ended);
                let Supervised::End { unpublished, .. } = &mut log[at] else {
                    unreachable!("an End entry");
                };
                *unpublished = false;
            }
            log.remove(place(log, 1, starting));
            let at = place(log, 0, recovered);
            let Supervised::Recovered { run, .. } = &mut log[at] else {
                unreachable!("a Recovered entry");
            };
            *run = boot;
        });
        let (rule, what) = ended_child.expect("a recovery under an ended child fails");
        assert_eq!(rule, STARTING_FIRST, "opens {opens}: {what}");
        let recovery = format!("incarnation {} recovered", boot.1.get());
        assert!(what.ends_with(&recovery), "opens {opens}: {what}");
    }
    // A `Starting` status and its recovery behind the end of their own child, which no start follows: the boot
    // child's end stands ahead of its `Starting` status. It fails at that status, and the successor's legal
    // entries behind it change nothing.
    let behind_end = failed(&report, |log| {
        log.remove(place(log, 0, closed));
        let at = place(log, 0, ended);
        let Supervised::End {
            host,
            incarnation,
            label,
            ..
        } = log.remove(at)
        else {
            unreachable!("an End entry");
        };
        let end = Supervised::End {
            host,
            incarnation,
            label,
            unpublished: false,
        };
        let at = place(log, 0, starting);
        log.insert(at, end);
    });
    let (rule, what) = behind_end.expect("a Starting status behind its child's end fails");
    assert_eq!(rule, STARTING_FIRST, "{what}");
    let status = format!(
        "incarnation {} published Starting behind an end with no start between them",
        boot.1.get()
    );
    assert!(what.ends_with(&status), "{what}");
    // A `Starting` status and its recovery under a greater number than the start ahead of them gave break the
    // second clause alone, and a second start under the number of the start ahead of it, with no status of
    // its own, the third alone.
    let ungranted = failed(&report, |log| {
        let second = place(log, 1, starting);
        let Supervised::Starting { run: given, .. } = log[second] else {
            unreachable!("a Starting entry");
        };
        let above = crate::host::link::Incarnation::new(given.1.get() + 1);
        let above = above.expect("a number above zero");
        for entry in log[second..].iter_mut().filter(|entry| own(entry)) {
            if let Supervised::Starting { run, .. } | Supervised::Recovered { run, .. } = entry {
                run.1 = above;
            }
        }
    });
    let (rule, what) = ungranted.expect("a status above its start's number fails");
    assert_eq!(rule, INCARNATIONS_INCREASE, "{what}");
    assert!(
        what.contains(" published Starting behind the start of "),
        "{what}"
    );
    let start =
        |entry: &Supervised| matches!(entry, Supervised::Start { host, .. } if host.get() == H0);
    let restarted = failed(&report, |log| {
        let second = place(log, 1, start);
        let again = log[second];
        log.insert(second + 1, again);
    });
    let (rule, what) = restarted.expect("a second start under one number fails");
    assert_eq!(rule, INCARNATIONS_INCREASE, "{what}");
    assert!(what.contains("the start of incarnation "), "{what}");
    // A log of starts alone, as a host's waits leave one: no `Starting` status and no recovery. Increasing
    // numbers pass, and a repeated or a lower number fails by the start clause.
    let waits = |numbers: [u64; 3]| {
        failed(&report, |log| {
            let Supervised::Start { host, .. } = log[place(log, 0, start)] else {
                unreachable!("a Start entry");
            };
            log.retain(|entry| !own(entry));
            for number in numbers {
                let incarnation = crate::host::link::Incarnation::new(number);
                log.push(Supervised::Start {
                    host,
                    incarnation: incarnation.expect("a number above zero"),
                    ended: None,
                });
            }
        })
    };
    assert_eq!(waits([1, 2, 3]), None);
    for numbers in [[1, 2, 2], [1, 3, 2]] {
        let (rule, what) = waits(numbers).expect("a start under no greater number fails");
        assert_eq!(rule, INCARNATIONS_INCREASE, "{numbers:?}: {what}");
        assert!(what.contains("the start of incarnation "), "{what}");
    }
}

/// A hand-over the volume's cell refuses on every try, on a seeded fleet. The link side holds s1's cell on H0
/// while the supervisor reads the end of s1's child with a final status: every publish try of the hand-over is
/// refused, the core abandons it after its count of tries and backs off, and the log closes the hand-over as
/// abandoned inside the call that read the end. The cell holds no status for the host's agent. The next start
/// of the process follows that close, under a greater incarnation and no exit label.
#[test]
fn a_hand_over_the_cell_refuses_on_every_try_is_abandoned_ahead_of_the_next_start() {
    let config = Config::supervised_kill(1);
    let mut draws = Draws::record(config.root);
    let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let host = fleet.topology.members[0].host;
    let first = fleet.start_run(0, 0);
    let placement = fleet.cells[0].placement;
    let last = Status::idle(placement.shard, placement.volume, first, Phase::Serving);
    let wire = Rc::clone(&fleet.supervisors.borrow()[&(0, 0)].wire);
    let cell = &wire.link.status;
    {
        let held = cell.hold();
        fleet.end_child(0, 0, Some(Box::new(last)));
        assert_eq!(*held, None, "a refused try stores nothing");
    }
    assert!(!cell.waiting());
    let closed = [
        Supervised::End {
            host,
            incarnation: first.1,
            label: None,
            unpublished: true,
        },
        Supervised::HandedOver {
            host,
            incarnation: first.1,
            published: false,
        },
    ];
    assert_eq!(fleet.cells[0].supervised.borrow()[1..], closed);
    {
        let supervisors = fleet.supervisors.borrow();
        let state = supervisors[&(0, 0)].core.state();
        assert!(matches!(state, State::Backoff { .. }), "{state:?}");
    }
    assert!(fleet.handed_over(0).is_empty());
    let next = fleet.start_run(0, 0);
    assert!(next.1 > first.1, "{next:?} follows {first:?}");
    let started = Supervised::Start {
        host,
        incarnation: next.1,
        ended: None,
    };
    assert_eq!(fleet.cells[0].supervised.borrow()[3..], [started]);
}

/// ONE-CORE-A-VOLUME, on a seeded fleet. H0 owns s1 and s2, two volumes, and its supervisors start a child for
/// each in one round, so both children carry one incarnation: the number alone tells the two apart nowhere. The
/// end of s1's child, with a final status of that run, reaches s1's supervisor: its core closes the hand-over
/// into s1's cell and backs off. The supervisor of s2 stands as it stood while its child runs on: its core's
/// state, its keeper, its child, its cell and its log are unchanged, and the agent's take of H0's cells returns
/// s1's status alone. s2's child then ends through its own handle.
#[test]
fn an_end_and_a_final_status_of_one_volume_leave_the_core_and_keeper_of_another_as_they_stood() {
    let config = Config::supervised_kill(1);
    let mut draws = Draws::record(config.root);
    let fleet = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS).expect("a recorded topology");
    let (first, second) = (fleet.start_run(0, 0), fleet.start_run(0, 1));
    assert_eq!(
        first.1, second.1,
        "the two volumes' children carry one incarnation"
    );
    let placement = |at: usize| fleet.cells[at].placement;
    assert_ne!(placement(0).volume, placement(1).volume);
    let other = || {
        let supervisors = fleet.supervisors.borrow();
        let of = &supervisors[&(0, 1)];
        let child = of.child.as_ref().map(|child| child.incarnation);
        (
            of.core.clone(),
            of.keeper.clone(),
            child,
            of.wire.link.status.waiting(),
        )
    };
    let (before, logged) = (other(), fleet.cells[1].supervised.borrow().clone());
    let last = Status::idle(
        placement(0).shard,
        placement(0).volume,
        first,
        Phase::Serving,
    );
    fleet.end_child(0, 0, Some(Box::new(last)));
    {
        let supervisors = fleet.supervisors.borrow();
        let of = &supervisors[&(0, 0)];
        assert!(
            matches!(of.core.state(), State::Backoff { .. }),
            "{:?}",
            of.core.state()
        );
        assert!(of.child.is_none());
        assert_eq!(of.keeper.status(first.1), Some(&last));
        assert_eq!(*of.wire.link.status.hold(), Some(last));
    }
    assert_eq!(other(), before);
    assert!(matches!(before.0.state(), State::Running { .. }));
    assert_eq!(before.1, Unpublished::new());
    assert_eq!(*fleet.cells[1].supervised.borrow(), logged);
    assert_eq!(fleet.handed_over(0), [last]);
    fleet.end_child(0, 1, None);
    let supervisors = fleet.supervisors.borrow();
    assert!(matches!(
        supervisors[&(0, 1)].core.state(),
        State::Backoff { .. }
    ));
}

/// A process whose tenure the fleet tears down with no next incarnation queued ends for its supervisor at once,
/// and the process its host next runs for the cell takes a start of its own from the core. Two runs of root 1
/// hold it: the ended handoff, where H4 hands s6 over and later takes it back, and the planned handoff to a
/// target whose attach ends, where H0 hands s3 over and later takes it back. In each the outgoing owner's exit
/// is `Stopped`: its supervisor reads the end under that label with no final status left, and the host's next
/// entry of the shard's log is a start under a greater incarnation that carries the label. The host's tenure
/// behind its takeover therefore runs under another run than the tenure the transfer stopped.
#[test]
fn an_owner_a_committed_transfer_stopped_ends_at_once_and_its_host_s_next_process_takes_a_new_start()
 {
    let runs = [
        (Config::handoff_ended(1), hosts::HANDOFF_CELL, 1005),
        (Config::planned_handoff_ended(1), hosts::HANDED, H0),
    ];
    for (config, cell, host) in runs {
        let report = run_shared(&config).expect("a run inside the limits");
        assert_eq!(starting_order(&report), None, "{}", report.summary());
        let shard = &report.shards[cell];
        let own: Vec<Supervised> = (shard.supervised.iter())
            .filter(|entry| entry.host().get() == host)
            .copied()
            .collect();
        let stopped = |entry: &Supervised| {
            matches!(
                entry,
                Supervised::End {
                    label: Some(Ended::Stopped),
                    unpublished: false,
                    ..
                }
            )
        };
        let at = own.iter().position(stopped);
        let at = at.unwrap_or_else(|| panic!("no end under Stopped: {own:?}"));
        let [
            Supervised::End {
                incarnation: ended, ..
            },
            Supervised::Start {
                incarnation: next,
                ended: Some(Ended::Stopped),
                ..
            },
            ..,
        ] = own[at..]
        else {
            panic!("{own:?}");
        };
        assert!(next > ended, "{next:?} follows {ended:?}");
        let hosts: Vec<u64> = (shard.activated.iter())
            .map(|(_, host)| host.get())
            .collect();
        assert_eq!(hosts, [host, host], "the boot's tenure and the takeover's");
    }
}

/// A deposed tenure's withdrawal ends the child that ran it and no child that started behind it. On a seeded
/// fleet H0's supervisor for s1 starts a child, and a takeover deposes the tenure it runs: the tenure's slot
/// keeps that child's handle. The host's next process for the cell takes a start of its own, where the
/// supervisor reads the first child's end, and a takeover deposes that tenure too. The first tenure then
/// withdraws: the supervisor's child is the second one, which runs on, and it reads no end. The second
/// tenure's withdrawal ends the second child, once, under the label `Deposed`. In the owner-isolation run of
/// root 1 a standby takes each of H0's three shards over and H0's deposed tenures withdraw: the first end H0's
/// supervisor reads for each shard is its boot child's, under `Deposed` and with no final status.
#[test]
fn a_deposed_tenure_s_withdrawal_ends_the_child_that_ran_it_and_no_child_behind_it() {
    let config = Config::supervised_kill(1);
    let mut fleet = hosted(&config);
    let host = fleet.topology.members[0].host;
    let first = fleet.start_run(0, KILLED);
    fleet.depose(KILLED, 0);
    let second = fleet.start_run(0, KILLED);
    fleet.depose(KILLED, 0);
    assert!(second.1 > first.1, "{second:?} follows {first:?}");
    let kept = |slot: usize| fleet.deposed_children.get(&slot).map(|kept| kept.child);
    assert_eq!([kept(0), kept(1)], [Some(first.1), Some(second.1)]);
    let logged = fleet.cells[KILLED].supervised.borrow().len();
    fleet.end_deposed(0, KILLED, kept(0), &Exit::Deposed);
    assert_eq!(
        fleet.cells[KILLED].supervised.borrow()[logged..],
        [],
        "the first tenure's withdrawal ends no child that started behind its own"
    );
    let ended = Supervised::End {
        host,
        incarnation: second.1,
        label: Some(Ended::Deposed),
        unpublished: false,
    };
    for _ in 0..2 {
        fleet.end_deposed(0, KILLED, kept(1), &Exit::Deposed);
        assert_eq!(fleet.cells[KILLED].supervised.borrow()[logged..], [ended]);
    }

    let report = run_shared(&Config::owner_isolation(1)).expect("a run inside the limits");
    assert_eq!(starting_order(&report), None, "{}", report.summary());
    for shard in &report.shards[..3] {
        let own: Vec<Supervised> = (shard.supervised.iter())
            .filter(|entry| entry.host().get() == H0)
            .copied()
            .collect();
        let [
            Supervised::Start {
                incarnation: boot, ..
            },
            Supervised::Starting { .. },
            Supervised::Recovered { .. },
            Supervised::End {
                incarnation: ended,
                label: Some(Ended::Deposed),
                unpublished: false,
                ..
            },
            ..,
        ] = own[..]
        else {
            panic!("the boot child's end under Deposed: {own:?}");
        };
        assert_eq!(ended, boot);
    }
}

/// The host-loss layout's fleet with no fault scripted, which a case plays to its boot tenures.
fn unscripted(config: &Config) -> (Fleet<'_>, Draws) {
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = faults::Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    (fleet, draws)
}

/// What a sample must leave as it stood: the shard's supervision log, and the core of `member`'s supervisor for
/// cell `at` with the handle of the child it holds.
type Stood = (
    Vec<Supervised>,
    Core,
    Option<crate::host::link::Incarnation>,
);

fn stood(fleet: &Fleet<'_>, member: usize, at: usize) -> Stood {
    let supervisors = fleet.supervisors.borrow();
    let of = &supervisors[&(member, at)];
    let child = of.child.as_ref().map(|child| child.incarnation);
    let log = fleet.cells[at].supervised.borrow().clone();
    (log, of.core.clone(), child)
}

/// The samples of cell `at`'s tenures among the statuses `member`'s agent takes this turn: each with its
/// volume, its run and its exit label.
fn sampled(
    fleet: &mut Fleet<'_>,
    live: &Live<'_>,
    (member, at): (usize, usize),
) -> Vec<(VolumeId, Run, Option<Ended>)> {
    let shard = fleet.cells[at].placement.shard;
    let now = fleet.detector_now();
    let statuses = fleet.statuses(live, member, now);
    let tenures =
        (statuses.iter()).filter(|status| status.shard == shard && status.tenure.is_some());
    tenures
        .map(|status| (status.volume, status.run(), status.ended))
        .collect()
}

/// The sample the agent takes of a deposed tenure asks the cell's supervisor for nothing, across a replacement of
/// the cell's volume (ONE-CORE-A-VOLUME). On the host-loss layout with no fault scripted, H3 pauses and s3's boot
/// tenure moves to a deposed slot, as a takeover moves the tenure it deposes: the slot keeps the volume the tenure
/// serves and the run and the exit label its child publishes with. The cell then moves to a replacement volume as
/// a first activation moves it: its placement names the replacement, and its supervisors start again, each with an
/// idle core that assigned no incarnation. H3 resumes, and its agent's turn samples the tenure ahead of the
/// tenure's withdrawal. The sample names the displaced volume under the boot child's run and label. The shard's
/// supervision log and the core of H3's supervisor for the cell stand as they stood: the replacement's core gave
/// no start to a process of the displaced volume, and holds no child.
#[test]
fn the_sample_of_a_deposed_tenure_across_a_replacement_takes_no_start_from_the_replacement_s_core()
{
    let config = Config::host_loss(1);
    let (fleet, draws) = unscripted(&config);
    let _inline = Inline::set();
    let at = hosts::FAULTED;
    let mut read = None;
    let ran = fleet.play_script_with(draws, |fleet, live, _| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let member = fleet.cells[at].holder;
        let displaced = fleet.cells[at].placement.volume;
        let boot = fleet.run_or_start(member, at);
        fleet.hosts[member].up = hosts::Up::Paused;
        let moved = live[at].take().expect("the boot tenure");
        live.push(Some(moved));
        fleet.depose(at, member);
        let replacement = VolumeId::new("vol-0f000000000000ccc").expect("a volume id");
        fleet.cells[at].placement.volume = replacement;
        fleet.retire_supervisors(at);
        fleet.hosts[member].up = hosts::Up::Running;
        let before = stood(fleet, member, at);
        let sample = sampled(fleet, live, (member, at));
        let after = stood(fleet, member, at);
        // The run's end closes the tenure on the volume it served.
        fleet.cells[at].placement.volume = displaced;
        read = Some((boot, displaced, sample, before, after));
        Ok(())
    });
    ran.expect("a run inside the limits");
    let (boot, displaced, sample, before, after) = read.expect("the script ran");
    assert_eq!(
        sample,
        [(displaced, boot, None)],
        "the sample carries what the slot kept at the deposition"
    );
    assert!(
        matches!(before.1.state(), State::Idle) && before.1.last().is_none(),
        "the replacement's core assigned no incarnation: {:?}",
        before.1.state()
    );
    assert_eq!(
        before.2, None,
        "the replacement's supervisor holds no child"
    );
    assert_eq!(
        after, before,
        "the sample left the supervision log and the replacement's core as they stood"
    );
}

/// The sample the agent takes of a deposed tenure leaves a queued incarnation its start. On the host-loss layout
/// with no fault scripted, s3's record comes to name its standby owner and H3 standby, and s3's boot tenure on H3
/// moves to a deposed slot, as that takeover deposes it. H3's wait runs under the child that ran the tenure, and
/// its next period, which carries a witness, ends `Rerun(Records)` at its role read: the child ended there, and
/// the process's next incarnation is queued. H3's agent then takes its turn ahead of that incarnation's. Its
/// sample of the deposed tenure carries the run and the label the slot kept, and the shard's supervision log and
/// the core and child of H3's supervisor stand as they stood: the sample read no end and took no start. The queued
/// incarnation then reads the child's one end and takes the one start behind it, both under the label `Rerun`.
#[test]
fn the_sample_of_a_deposed_tenure_ahead_of_a_queued_retry_leaves_the_retry_its_one_labelled_start()
{
    use super::super::host_tests::commit_shard;
    use crate::failover::detect::host::Revalidated;
    use crate::storage::store::sim::Arm;
    let config = Config::host_loss(1);
    let (fleet, draws) = unscripted(&config);
    let _inline = Inline::set();
    let at = hosts::FAULTED;
    let mut read = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let member = fleet.cells[at].holder;
        let host = fleet.topology.members[member].host;
        let volume = fleet.cells[at].placement.volume;
        let boot = fleet.run_or_start(member, at);
        let record = fleet.record_now(at);
        let taker = record.standby.expect("s3's standby");
        let taken = ShardRecord {
            owner: taker,
            standby: Some(host),
            attempts: record.attempts + 1,
            ..record
        };
        commit_shard(fleet, &taken);
        // The takeover that writes such a record holds the cell from its commit and deposes the tenure it
        // found, and the hosts of the zone read the record.
        fleet.cells[at].holder = fleet.member_of(taker).expect("the taker's member");
        let moved = live[at].take().expect("the boot tenure");
        live.push(Some(moved));
        fleet.depose(at, member);
        fleet.reread_hosts(at);
        fleet.standby_waits();
        // The period's volume read passes and its shard read returns the version before the move.
        for arm in [Arm::Pass, Arm::StaleRead] {
            fleet.faults.store.borrow_mut().arm(member as u32, arm);
        }
        let witness = Revalidated {
            shard: taken.shard,
            target: crate::failover::retire::Target::of(&taken),
            until_us: u64::MAX,
        };
        fleet.take_over(live, slots, member, (taken.active, witness, 0))?;
        let refused = fleet.log.takeovers.last().and_then(|of| of.refused.clone());
        assert_eq!(refused.as_deref(), Some("Rerun(Records)"));
        assert!(
            fleet.awaits_rerun(member, at),
            "the child ended at its role read and its next incarnation is queued"
        );
        let before = stood(fleet, member, at);
        let sample = sampled(fleet, live, (member, at));
        let after = stood(fleet, member, at);
        let (_, after_loss) =
            (fleet.refused.remove(&(at, member))).expect("the queued incarnation");
        fleet.rerun_refused(live, slots, (at, member, after_loss))?;
        let retried = fleet.cells[at].supervised.borrow().clone();
        read = Some((host, (volume, boot), sample, before, after, retried));
        Ok(())
    });
    ran.expect("a run inside the limits");
    let (host, (volume, boot), sample, before, after, retried) = read.expect("the script ran");
    assert_eq!(
        sample,
        [(volume, boot, None)],
        "the sample carries what the slot kept at the deposition"
    );
    assert_eq!(before.2, Some(boot.1), "the child that ran the tenure");
    assert_eq!(
        after, before,
        "the sample left the supervision log, the core and its child as they stood"
    );
    let end = Supervised::End {
        host,
        incarnation: boot.1,
        label: Some(Ended::Rerun),
        unpublished: false,
    };
    let own: Vec<Supervised> = (retried[before.0.len()..].iter())
        .filter(|entry| entry.host() == host)
        .copied()
        .collect();
    let [
        read,
        Supervised::Start {
            incarnation: next,
            ended: Some(Ended::Rerun),
            ..
        },
        Supervised::Starting {
            run: announced,
            ended: Some(Ended::Rerun),
            ..
        },
        Supervised::Recovered { .. },
    ] = own[..]
    else {
        panic!("the child's one end and the retry's one start, each under `Rerun`: {own:?}");
    };
    assert_eq!(read, end, "the queued incarnation reads the child's end");
    assert!(next > boot.1, "{next:?} follows {boot:?}");
    assert_eq!(announced.1, next);
}

/// ONE-CORE-A-VOLUME across a replacement. On a seeded fleet H0's supervisors start a child for s1 and for s2,
/// and s1's child exits `Rerun`. The cell's supervisors then end with its volume
/// ([`Fleet::retire_supervisors`]): s1's holds an idle core that assigned no incarnation, an empty keeper, an
/// empty cell and no child, and s2's stands as it stood. The next start for s1 reads no end: the log gains one
/// start under no label, with a greater incarnation. In the lone-loss run of root 1 H0 takes the shard of the
/// lost volume over, holds, and activates the replacement by the fresh path: the start ahead of that activation's
/// `Starting` status carries no label, and the entry ahead of it is no end, where the displaced volume's
/// supervisor read its held child's end there and gave the replacement's first start that child's label.
#[test]
fn a_replacement_volume_s_first_start_comes_from_a_supervisor_that_read_no_end() {
    let config = Config::supervised_kill(1);
    let fleet = hosted(&config);
    let (first, beside) = (fleet.start_run(0, KILLED), fleet.start_run(0, 1));
    fleet.note_exit(0, KILLED, &Exit::Rerun(crate::host::Rerun::Records));
    let logged = fleet.cells[KILLED].supervised.borrow().len();
    fleet.retire_supervisors(KILLED);
    {
        let supervisors = fleet.supervisors.borrow();
        let of = &supervisors[&(0, KILLED)];
        assert!(
            matches!(of.core.state(), State::Idle),
            "{:?}",
            of.core.state()
        );
        assert_eq!(of.core.last(), None);
        assert!(of.child.is_none());
        assert_eq!(of.keeper, Unpublished::new());
        assert!(!of.wire.link.status.waiting());
        let other = supervisors[&(0, 1)].child.as_ref();
        assert_eq!(other.map(|child| child.incarnation), Some(beside.1));
    }
    let next = fleet.start_run(0, KILLED);
    assert!(next.1 > first.1, "{next:?} follows {first:?}");
    let started = Supervised::Start {
        host: fleet.topology.members[0].host,
        incarnation: next.1,
        ended: None,
    };
    assert_eq!(fleet.cells[KILLED].supervised.borrow()[logged..], [started]);

    let report = run_shared(&Config::lost_alone(1)).expect("a run inside the limits");
    assert_eq!(starting_order(&report), None, "{}", report.summary());
    let shard = &report.shards[hosts::FAULTED];
    let own: Vec<Supervised> = (shard.supervised.iter())
        .filter(|entry| entry.host().get() == H0)
        .copied()
        .collect();
    let starting = |entry: &Supervised| matches!(entry, Supervised::Starting { .. });
    let fresh = own.iter().rposition(starting);
    let fresh = fresh.unwrap_or_else(|| panic!("no Starting status of H0: {own:?}"));
    assert!(fresh >= 2, "{own:?}");
    assert!(
        matches!(own[fresh - 1], Supervised::Start { ended: None, .. }),
        "{own:?}"
    );
    assert!(!matches!(own[fresh - 2], Supervised::End { .. }), "{own:?}");
}

/// Control: the no-crash plant removes the kill from the scenario's script, as it removes a crash. The legal
/// script holds the kill. Under the plant the script holds none, the report reads planted, the run counts no
/// crash, the killed cell's log holds its boot start and no end, both witnesses of the scenario are missing, and
/// the volume check reads unrun under "no crash episode ran".
#[test]
fn control_the_no_crash_plant_runs_no_kill_and_no_supervised_restart() {
    let kills = |config: &Config| {
        let (script, _) = config.script();
        let kill = |episode: &faults::Episode| matches!(episode.action, faults::Action::Kill(_));
        script.iter().filter(|episode| kill(episode)).count()
    };
    let legal = Config::supervised_kill(1);
    assert_eq!(kills(&legal), 1);
    let config = legal.hostile(Plant::NoCrashEpisode, 0);
    assert_eq!(kills(&config), 0);
    let report = run(&config).expect("a run inside the limits");
    assert!(report.planted, "{}", report.summary());
    assert_eq!(report.crashes, 0, "{}", report.summary());
    let log = killed_log(&report);
    assert!(
        matches!(
            log[..],
            [
                Supervised::Start { .. },
                Supervised::Starting { .. },
                Supervised::Recovered { .. }
            ]
        ),
        "{log:?}"
    );
    assert_eq!(
        kill_witnesses(&report),
        [(false, FINAL_HANDED_OVER), (false, SUPERVISED_RESTART)]
    );
    assert_eq!(
        report.verdicts.keeps_volume,
        Verdict::Unrun(oracles::NO_CRASH)
    );
}

/// A hosted run reads planted where its plant took an episode out of the script the run plays. The kill
/// scenario's script loses its kill under [`Plant::NoCrashEpisode`] and under [`Plant::FaultUnarmed`]: each
/// report reads planted, and the flag beside the script ([`Config::script`]) stays false, as it reports a
/// removed aimed reconciler read and nothing else. The one episode of the scripted handoff is no loss, so its
/// script stands whole under each plant and its report reads unplanted, and the settle scenario, whose script is
/// empty, reads unplanted once its hosts started. A fleet of the kill scenario under the no-crash plant reads
/// planted once its hosts started, and unplanted where a test replaced its script ahead of that start: the plant
/// took nothing out of the script that fleet plays.
#[test]
fn a_hosted_run_reads_planted_where_its_plant_took_an_episode_out_of_the_script_it_plays() {
    let whole = Config::handoff(1).script().0.len();
    assert_eq!(whole, 1);
    assert!(Config::settle(1).script().0.is_empty());
    for plant in [Plant::NoCrashEpisode, Plant::FaultUnarmed] {
        let kill = Config::supervised_kill(1).hostile(plant, 0);
        let (script, unaimed) = kill.script();
        assert!(script.is_empty() && !unaimed, "{plant:?}");
        let report = run(&kill).expect("a run inside the limits");
        assert!(report.planted, "{plant:?}: {}", report.summary());
        let handoff = Config::handoff(1).hostile(plant, 0);
        assert_eq!(handoff.script().0.len(), whole, "{plant:?}");
        let report = run(&handoff).expect("a run inside the limits");
        assert!(!report.planted, "{plant:?}: {}", report.summary());
        let settle = Config::settle(1).hostile(plant, 0);
        assert!(!hosted(&settle).planted, "{plant:?}: an empty script");
    }
    let config = Config::supervised_kill(1).hostile(Plant::NoCrashEpisode, 0);
    assert!(
        hosted(&config).planted,
        "the scenario's script, less its kill"
    );
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(&config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.faults = faults::Faults::new(Vec::new(), fleet.topology.members.len());
    fleet.alarms.scripted = true;
    fleet.start_hosts();
    assert!(!fleet.planted, "a script the test installed");
}

/// A park's end leaves the exit of the incarnation that parked as the label of its end. In the ended handoff of
/// root 1 the target H1 restarts s6 over its ended attach, is refused and parks; the park's last view period
/// ends `Rerun(RoleChanged)`, and the process reruns. The supervisor reads the parked incarnation's end under
/// the label of the refusal that parked it, the label the next start carries, and not under the label of the
/// period that ended the park.
#[test]
fn a_park_s_end_keeps_the_parking_exit_as_the_label_of_the_incarnation_s_end() {
    const H1: u64 = 1002;
    let report = run_shared(&Config::handoff_ended(1)).expect("a run inside the limits");
    let [park] = &report.hosts.parks[..] else {
        panic!("one park: {:?}", report.hosts.parks);
    };
    assert_eq!(park.host, H1);
    let (_, left) = park.left.clone().expect("the park ends");
    let left = left.expect("the park's last period ended with an exit");
    let (parking, leaving) = (Ended::from(&park.exit), Ended::from(&left));
    assert_ne!(parking, leaving, "{park:?}");
    let shard = &report.shards[hosts::HANDOFF_CELL];
    let own: Vec<Supervised> = (shard.supervised.iter())
        .filter(|entry| entry.host().get() == H1)
        .copied()
        .collect();
    let ended = |entry: &Supervised| matches!(entry, Supervised::End { .. });
    let last = own.iter().rposition(ended);
    let last = last.unwrap_or_else(|| panic!("no end of H1: {own:?}"));
    let [
        Supervised::End { label, .. },
        Supervised::Start { ended: behind, .. },
        ..,
    ] = own[last..]
    else {
        panic!("{own:?}");
    };
    assert_eq!((label, behind), (Some(parking), Some(parking)), "{own:?}");
}

/// ONE-CORE-A-VOLUME, the refusal of another volume's final status. H0's supervisors for s1 and s2 start a child
/// each in one round, so both children carry one incarnation, and the end of s2's child comes with a final
/// status of s1's volume. The keeper and the core tell the two by incarnation alone and would hand that status
/// over into s2's cell: the fleet's one end site refuses it.
#[test]
#[should_panic(expected = "a final status of another volume reached the supervisor of cell 1")]
fn the_supervisor_of_a_cell_refuses_a_final_status_of_another_volume() {
    let config = Config::supervised_kill(1);
    let fleet = hosted(&config);
    let (first, second) = (fleet.start_run(0, 0), fleet.start_run(0, 1));
    assert_eq!(first.1, second.1, "one incarnation on both volumes");
    let placement = fleet.cells[0].placement;
    let last = Status::idle(placement.shard, placement.volume, first, Phase::Serving);
    fleet.end_child(0, 1, Some(Box::new(last)));
}

/// The refusal of another run's final status. H0's and H1's supervisors for s1 start a child each in one round:
/// the two processes of one volume carry one incarnation and two process ids. The end of H0's child comes with
/// a final status of H1's run, which names the cell's volume and the child's incarnation: the fleet's one end
/// site refuses it by its run.
#[test]
#[should_panic(expected = "a final status of another run reached the supervisor of cell 0")]
fn the_supervisor_of_a_cell_refuses_a_final_status_of_another_run() {
    let config = Config::supervised_kill(1);
    let fleet = hosted(&config);
    let (own, other) = (fleet.start_run(0, 0), fleet.start_run(1, 0));
    assert_eq!(own.1, other.1, "one incarnation on both hosts");
    assert_ne!(own.0, other.0, "two processes");
    let placement = fleet.cells[0].placement;
    let last = Status::idle(placement.shard, placement.volume, other, Phase::Serving);
    fleet.end_child(0, 0, Some(Box::new(last)));
}

/// The witness of the supervised restart is the killed run's successor serving on the killed owner's host. The
/// legal report of root 1 reaches both witnesses. Each of eight edits of it leaves the restart's witness missing:
/// the swept recovery behind the kill on another host, as a standby's takeover records one; a tenure of the
/// shard activated on another host; the successor's start under an exit label; the successor's `Starting`
/// status under another number than its start gave; the successor's role read never returned, with its
/// `Recovered` entry gone; the successor ended at a failed role read and a retry behind it, under a later
/// incarnation, as the incarnation that recovered and swept; a successor that announced nothing and ended under
/// no label between the hand-over's close and the start of the child that announced, recovered and swept; and a
/// recovery with no sweep as the shard's last, behind the swept one. The silent successor's log keeps the
/// witness of the final status handed over and passes the Starting-order oracle, which holds a start that
/// announces nothing to its number and to no open hand-over alone.
#[test]
fn the_restart_witness_needs_the_killed_run_s_successor_to_serve_on_its_own_host() {
    let report = passing(&Config::supervised_kill(1));
    assert_eq!(
        kill_witnesses(&report),
        [(true, FINAL_HANDED_OVER), (true, SUPERVISED_RESTART)]
    );
    let missing = |edit: &dyn Fn(&mut ShardReport)| {
        let mut report = report.clone();
        edit(&mut report.shards[KILLED]);
        kill_witnesses(&report).contains(&(false, SUPERVISED_RESTART))
    };
    let other = Host::new(1002).expect("H1");
    assert!(missing(&|shard| {
        let behind = shard.recoveries.iter_mut().find(|r| r.after_crash);
        behind.expect("the restart's recovery").host = other;
    }));
    assert!(missing(&|shard| {
        let (tenure, _) = *shard.activated.last().expect("the restart's tenure");
        shard.activated.push((tenure, other));
    }));
    let own = |entry: &&mut Supervised| entry.host().get() == H0;
    assert!(missing(&|shard| {
        let log = shard.supervised.iter_mut().rev();
        let start = log.filter(own).find_map(|entry| match entry {
            Supervised::Start { ended, .. } => Some(ended),
            _ => None,
        });
        *start.expect("the successor's start") = Some(Ended::Rerun);
    }));
    assert!(missing(&|shard| {
        let log = shard.supervised.iter_mut().rev();
        let run = log.filter(own).find_map(|entry| match entry {
            Supervised::Starting { run, .. } => Some(run),
            _ => None,
        });
        let run = run.expect("the successor's status");
        let above = crate::host::link::Incarnation::new(run.1.get() + 1);
        run.1 = above.expect("a number above zero");
    }));
    // The successor's role read never returned.
    assert!(missing(&|shard| {
        let recovered = |entry: &Supervised| matches!(entry, Supervised::Recovered { .. });
        let own = |entry: &Supervised| entry.host().get() == H0;
        let last = shard
            .supervised
            .iter()
            .rposition(|entry| own(entry) && recovered(entry));
        shard
            .supervised
            .remove(last.expect("the successor's recovery"));
    }));
    // The successor ended at a failed role read, and its retry recovered: the swept recovery is the retry's.
    assert!(missing(&|shard| {
        let log = &mut shard.supervised;
        let (host, run) = (log.iter().rev())
            .find_map(|entry| match *entry {
                Supervised::Recovered { host, run, .. } if host.get() == H0 => Some((host, run)),
                _ => None,
            })
            .expect("the successor's recovery");
        let later = crate::host::link::Incarnation::new(run.1.get() + 1);
        let later = later.expect("a number above zero");
        let retry = (run.0, later);
        log.extend([
            Supervised::End {
                host,
                incarnation: run.1,
                label: Some(Ended::Rerun),
                unpublished: false,
            },
            Supervised::Start {
                host,
                incarnation: later,
                ended: Some(Ended::Rerun),
            },
            Supervised::Starting {
                host,
                run: retry,
                phase: Phase::Starting,
                ended: Some(Ended::Rerun),
                requests: 0,
                commands: 0,
            },
            Supervised::Recovered {
                host,
                run: retry,
                requests: 2,
                commands: 1,
            },
        ]);
    }));
    // The core's next start behind the kill announced nothing and ended under no label, and the child behind
    // it announced, recovered and swept: the silent child takes the number the legal successor carried, and the
    // serving child's entries the next one.
    let mut silent = report.clone();
    {
        let log = &mut silent.shards[KILLED].supervised;
        let own = |entry: &Supervised| entry.host().get() == H0;
        let start = |entry: &Supervised| own(entry) && matches!(entry, Supervised::Start { .. });
        let at = log.iter().rposition(start).expect("the successor's start");
        let Supervised::Start {
            host,
            incarnation: next,
            ended: None,
        } = log[at]
        else {
            panic!("the successor's start under no label: {log:?}");
        };
        let serving = crate::host::link::Incarnation::new(next.get() + 1);
        let serving = serving.expect("a number above zero");
        for entry in log[at..].iter_mut().filter(|entry| own(entry)) {
            match entry {
                Supervised::Start { incarnation, .. } => *incarnation = serving,
                Supervised::Starting { run, .. } | Supervised::Recovered { run, .. } => {
                    run.1 = serving;
                }
                Supervised::End { .. } | Supervised::HandedOver { .. } => {}
            }
        }
        let ended = Supervised::End {
            host,
            incarnation: next,
            label: None,
            unpublished: false,
        };
        let started = Supervised::Start {
            host,
            incarnation: next,
            ended: None,
        };
        log.insert(at, ended);
        log.insert(at, started);
    }
    assert_eq!(
        starting_order(&silent),
        None,
        "the oracle passes the lifetime of a child that announces nothing"
    );
    assert_eq!(
        kill_witnesses(&silent),
        [(true, FINAL_HANDED_OVER), (false, SUPERVISED_RESTART)],
        "the child that served is no successor of the killed run"
    );
    // The shard's last recovery ran no sweep.
    assert!(missing(&|shard| {
        let last = shard.recoveries.last();
        let mut unswept = *last.expect("the restart's recovery");
        unswept.sweep = None;
        shard.recoveries.push(unswept);
    }));
}

/// `config`'s seeded fleet with its hosts started.
fn hosted(config: &Config) -> Fleet<'_> {
    let mut draws = Draws::record(config.root);
    let seeded = Fleet::seeded(config, &mut draws, WAIT_ROUNDS);
    let mut fleet = seeded.expect("a recorded topology");
    fleet.start_hosts();
    fleet
}

/// The statuses of `volume` among those `member`'s agent takes this turn from a fleet with no tenure, as run and
/// phase.
fn taken(
    fleet: &mut Fleet<'_>,
    member: usize,
    volume: crate::failover::records::VolumeId,
) -> Vec<(Run, Phase)> {
    let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
    let now = fleet.detector_now();
    let statuses = fleet.statuses(&live, member, now);
    let of = statuses.iter().filter(|status| status.volume == volume);
    of.map(|status| (status.run(), status.phase)).collect()
}

/// A volume's status cell keeps the later publication, and the agent's turn reads it, on a seeded fleet. H0's
/// supervisor for s1 hands a final status over. With no start behind it, the agent's turn takes that status, the
/// one status of the volume, and the cell is empty behind the take. With the successor's start behind the
/// hand-over's close and ahead of the agent's turn, the successor's publication replaced the untaken final
/// status: the cell is empty at the start, and the agent's turn reads the successor's held status under the
/// successor's run and no status of the predecessor's run. Under the planted early start the hand-over's publish
/// try follows the successor's start, and the agent's turn reads the predecessor's final status in place of the
/// successor's.
#[test]
fn the_agent_reads_the_later_publication_of_a_final_status_and_its_successor_s() {
    let held = || volumes::Held::of_restart(None);
    let legal = Config::supervised_kill(1);
    let ended = |fleet: &Fleet<'_>| {
        let first = fleet.start_run(0, KILLED);
        let placement = fleet.cells[KILLED].placement;
        let last = Status::idle(placement.shard, placement.volume, first, Phase::Serving);
        fleet.end_child(0, KILLED, Some(Box::new(last)));
        (first, placement.volume)
    };
    let mut fleet = hosted(&legal);
    let (first, volume) = ended(&fleet);
    assert_eq!(taken(&mut fleet, 0, volume), [(first, Phase::Serving)]);
    assert!(
        !fleet.wire(0, KILLED).link.status.waiting(),
        "the take emptied the cell"
    );

    let mut fleet = hosted(&legal);
    let (first, volume) = ended(&fleet);
    let wire = Rc::clone(&fleet.supervisors.borrow()[&(0, KILLED)].wire);
    let cell = &wire.link.status;
    assert!(cell.waiting(), "the final status stands untaken");
    let next = fleet.start_run(0, KILLED);
    assert!(next.1 > first.1, "{next:?} follows {first:?}");
    assert!(!cell.waiting(), "the successor's publication replaced it");
    fleet.held(KILLED, 0, held());
    assert_eq!(taken(&mut fleet, 0, volume), [(next, Phase::Held)]);

    let early = legal.hostile(Plant::EarlyStart, KILLED as u32);
    let mut fleet = hosted(&early);
    let (first, volume) = ended(&fleet);
    let next = fleet.start_run(0, KILLED);
    assert!(next.1 > first.1, "{next:?} follows {first:?}");
    fleet.held(KILLED, 0, held());
    assert_eq!(taken(&mut fleet, 0, volume), [(first, Phase::Serving)]);
}

/// A final status a hand-over published reaches the host's agent where the process's next child publishes
/// nothing over it, on a seeded fleet. H0's supervisor for s1 hands a final status over, and the host next runs
/// the process with a start that announces nothing: a wait's child takes its start from the core through
/// [`Fleet::run_or_start`] and runs no `begin`, so no publication of its own replaces the final status in the
/// volume's cell. The agent's turn builds no status of the volume and takes the final status, the one status
/// of the volume, under the ended run, and the cell is empty behind the take.
#[test]
fn a_handed_over_final_status_reaches_the_agent_behind_a_start_that_publishes_nothing() {
    let legal = Config::supervised_kill(1);
    let mut fleet = hosted(&legal);
    let first = fleet.start_run(0, KILLED);
    let placement = fleet.cells[KILLED].placement;
    let last = Status::idle(placement.shard, placement.volume, first, Phase::Serving);
    fleet.end_child(0, KILLED, Some(Box::new(last)));
    let next = fleet.run_or_start(0, KILLED);
    assert!(next.1 > first.1, "{next:?} follows {first:?}");
    assert_eq!(
        taken(&mut fleet, 0, placement.volume),
        [(first, Phase::Serving)],
        "the final status stands in the cell behind a start that publishes nothing"
    );
    assert!(
        !fleet.wire(0, KILLED).link.status.waiting(),
        "the take emptied the cell"
    );
}

/// A handed-over final status whose take the cell refused stays the hand-over's, on a seeded fleet. H0's
/// supervisor for s1 hands a final status over, and the agent's turn finds the volume's cell held, as the
/// publishing side holds it for the instant of a publication: the turn's take returns nothing, and the turn
/// hands the agent no status of the volume. The status stands in the cell and is no incarnation's
/// announcement. The next turn takes it as the hand-over's and hands it to the agent as the volume's one
/// status of the turn, under the ended run, and the cell is empty behind the take. The agent receives it once:
/// the turn behind it holds the `Withdrawn` status the fleet makes for a status of its own whose publication
/// stopped, which follows no announcement, and the turn behind that holds no status of the volume.
#[test]
fn a_handed_over_final_status_whose_take_the_cell_refused_reaches_the_agent_as_the_hand_over_s() {
    let legal = Config::supervised_kill(1);
    let mut fleet = hosted(&legal);
    let first = fleet.start_run(0, KILLED);
    let placement = fleet.cells[KILLED].placement;
    let volume = placement.volume;
    let last = Status::idle(placement.shard, volume, first, Phase::Serving);
    fleet.end_child(0, KILLED, Some(Box::new(last)));
    let wire = fleet.wire(0, KILLED);
    {
        let held = wire.link.status.hold();
        assert_eq!(
            taken(&mut fleet, 0, volume),
            [],
            "the cell refused the take"
        );
        assert_eq!(*held, Some(last), "the refused take left the status");
    }
    assert!(
        fleet.announced(0).is_empty(),
        "the status that stands in the cell is no incarnation's announcement"
    );
    assert_eq!(taken(&mut fleet, 0, volume), [(first, Phase::Serving)]);
    assert!(!wire.link.status.waiting(), "the take emptied the cell");
    assert_eq!(
        taken(&mut fleet, 0, volume),
        [(first, Phase::Withdrawn)],
        "the final status was the fleet's own status of the volume in the turn that took it"
    );
    assert_eq!(taken(&mut fleet, 0, volume), []);
}

/// A final status an incarnation published itself reaches the host's agent behind a start that publishes
/// nothing, on a seeded fleet. An incarnation of H0's process for s1 publishes its held final status to the
/// volume's cell, as a restart held behind its bump publishes one, and ends: its supervisor reads the end with no
/// final status left unpublished. The host next runs the process with a start that announces nothing
/// ([`Fleet::run_or_start`]). That start takes nothing from the cell, whoever published the status it holds: the
/// agent's next turn, which builds no status of the volume, receives the held final status, the one status of
/// the volume, under the ended run, and the cell is empty behind the take.
#[test]
fn a_final_status_an_incarnation_published_reaches_the_agent_behind_a_start_that_publishes_nothing()
{
    let legal = Config::supervised_kill(1);
    let mut fleet = hosted(&legal);
    let placement = fleet.cells[KILLED].placement;
    let (_, first, _, wire) = fleet.start(0, KILLED);
    let held = Status {
        ended: Some(Ended::Held),
        ..Status::idle(placement.shard, placement.volume, first, Phase::Held)
    };
    assert!(wire.link.status.publish(held), "the volume's cell is free");
    fleet.end_child(0, KILLED, None);
    let next = fleet.run_or_start(0, KILLED);
    assert!(next.1 > first.1, "{next:?} follows {first:?}");
    assert!(
        wire.link.status.waiting(),
        "the start that announces nothing left the status in the cell"
    );
    assert_eq!(
        taken(&mut fleet, 0, placement.volume),
        [(first, Phase::Held)],
        "the agent receives the held final status the incarnation published"
    );
    assert!(!wire.link.status.waiting(), "the take emptied the cell");
}

/// A final status a hand-over published stays the hand-over's across an announcing start whose take the cell
/// refused, and the successor's log keeps its own announcement alone. On the host-loss layout with no fault
/// scripted, the supervisor of H1's process for s5 hands a final status over, and the process's next
/// incarnation starts while the volume's cell is held, as its publishing side holds it for the instant of a
/// publication: the start's take returns nothing, the status stands in the cell, and the hand-over's marker
/// stands with it. The cell is free again ahead of the incarnation's `begin`. The reading of the clock that
/// dates the incarnation's start takes the final status as the link side takes a cell, which clears the marker,
/// and the log keeps no `Starting` entry for it: the incarnation's one `Starting` entry is its own publication's,
/// under the run its start gave, and its recovery follows it. The agent's next turn receives the final status
/// and then the successor's `Starting` status, in the order the volume published them.
#[test]
fn a_final_status_a_refused_take_left_in_the_cell_is_no_starting_entry_of_the_successor() {
    use super::super::owners;
    let config = Config::host_loss(1);
    let (fleet, draws) = unscripted(&config);
    let _inline = Inline::set();
    let (at, member) = (hosts::HANDOFF_CELL, 1);
    let mut read = None;
    let ran = fleet.play_script_with(draws, |fleet, live, slots| {
        for _ in 0..hosts::TAIL_ROUNDS {
            fleet.turn(live);
        }
        let of = fleet.topology.members[member];
        let placement = fleet.cells[at].placement;
        let first = fleet.run_or_start(member, at);
        let last = Status::idle(placement.shard, placement.volume, first, Phase::Serving);
        fleet.end_child(member, at, Some(Box::new(last)));
        let wire = fleet.wire(member, at);
        assert!(wire.handed.get(), "the hand-over published the status");
        let logged = fleet.cells[at].supervised.borrow().len();
        let started = {
            let held = wire.link.status.hold();
            let started = fleet.start(member, at);
            assert_eq!(*held, Some(last), "the refused take left the status");
            started
        };
        assert!(
            wire.handed.get(),
            "the hand-over's marker stands behind the take the cell refused"
        );
        let next = started.1;
        let local = fleet.cells[at].local_of(member);
        let (pair, local) = local.expect("the standby's local record");
        let ground = slots.take(member);
        let mut client = fleet.owner_client(member, at);
        let mut local = owners::OwnerLocal(local);
        let mut plane = crate::failover::fresh::tests::plane();
        let mut refusals = crate::failover::fresh::Refusals::default();
        let sources = (&mut local, &mut plane, &mut refusals);
        let cell = (&fleet.cells[at], of, pair);
        let incarnation = owners::incarnate(cell, started, ground.0, &mut client, sources);
        assert!(
            matches!(incarnation, owners::Incarnation::Waits(_)),
            "the record names H1 standby"
        );
        drop(incarnation);
        drop(client);
        assert!(
            !wire.handed.get(),
            "the link side's take of the final status cleared the marker"
        );
        let own: Vec<Supervised> = (fleet.cells[at].supervised.borrow()[logged..].iter())
            .filter(|entry| entry.host() == of.host)
            .copied()
            .collect();
        let now = fleet.detector_now();
        let statuses = fleet.statuses(live, member, now);
        let received: Vec<(Run, Phase)> = (statuses.iter())
            .filter(|status| status.volume == placement.volume)
            .map(|status| (status.run(), status.phase))
            .collect();
        read = Some((first, next, own, received));
        Ok(())
    });
    ran.expect("a run inside the limits");
    let (first, next, own, received) = read.expect("the script ran");
    assert!(next.1 > first.1, "{next:?} follows {first:?}");
    let [
        Supervised::Start {
            incarnation: granted,
            ended: None,
            ..
        },
        Supervised::Starting {
            run: announced,
            phase: Phase::Starting,
            requests: 0,
            commands: 0,
            ..
        },
        Supervised::Recovered { run: recovered, .. },
    ] = own[..]
    else {
        panic!("the successor's start, its one Starting entry and its recovery: {own:?}");
    };
    assert_eq!((granted, announced, recovered), (next.1, next, next));
    assert_eq!(
        received.get(..2),
        Some(&[(first, Phase::Serving), (next, Phase::Starting)][..]),
        "the agent receives the final status and then the successor's Starting status: {received:?}"
    );
}

/// A replacement keeps what the link side took for a host's agent that runs on, and a host's boot drops it, on
/// a seeded fleet. An incarnation of H0's process for s1 publishes `Starting`, and the link side takes the
/// status ahead of the agent's turn. Where the cell's supervisors then end with a displaced volume
/// ([`Fleet::retire_supervisors`]), the supervisor starts again on a new link, and the agent's next turn still
/// receives the status the link side took for it. Where the host boots instead
/// ([`Fleet::reset_supervisors`]), the agent that would have received the status is gone with it, and the turn
/// receives none.
#[test]
fn a_retirement_keeps_the_statuses_the_link_side_took_for_the_agent_and_a_boot_drops_them() {
    let config = Config::supervised_kill(1);
    for boots in [false, true] {
        let mut fleet = hosted(&config);
        let placement = fleet.cells[KILLED].placement;
        let (_, run, ended, wire) = fleet.start(0, KILLED);
        let starting = Status {
            ended,
            ..Status::idle(placement.shard, placement.volume, run, Phase::Starting)
        };
        assert!(wire.link.status.publish(starting));
        assert_eq!(wire.take(), Some(starting));
        drop(wire);
        match boots {
            true => fleet.reset_supervisors(0),
            false => fleet.retire_supervisors(KILLED),
        }
        let expected = match boots {
            true => Vec::new(),
            false => vec![(run, Phase::Starting)],
        };
        assert_eq!(
            taken(&mut fleet, 0, placement.volume),
            expected,
            "boots {boots}"
        );
    }
}

/// The `Withdrawn` status the fleet makes for a publication that stopped carries the exit label its run's start
/// carried, on a seeded fleet. H0's process for s1 exits `Rerun`, and its next incarnation starts behind that
/// end, under the label `Rerun`, and holds: the agent's turn receives the hold's `Held` status, which carries
/// the label of its own exit. The hold ends with nothing published in the turn behind it, so the fleet makes the
/// `Withdrawn` status of that run: it carries `Rerun`, as every status of the run that carries no label of its
/// own does, and the turn behind it holds no status of the volume.
#[test]
fn the_withdrawn_status_of_a_stopped_publication_carries_the_label_its_run_s_start_carried() {
    let config = Config::supervised_kill(1);
    let mut fleet = hosted(&config);
    let volume = fleet.cells[KILLED].placement.volume;
    let first = fleet.start_run(0, KILLED);
    fleet.note_exit(0, KILLED, &Exit::Rerun(crate::host::Rerun::Records));
    let next = fleet.start_run(0, KILLED);
    assert!(next.1 > first.1, "{next:?} follows {first:?}");
    fleet.held(KILLED, 0, volumes::Held::of_restart(None));
    let labelled = |fleet: &mut Fleet<'_>| -> Vec<(Run, Phase, Option<Ended>)> {
        let live: Live<'_> = fleet.cells.iter().map(|_| None).collect();
        let now = fleet.detector_now();
        let statuses = fleet.statuses(&live, 0, now);
        let of = statuses.iter().filter(|status| status.volume == volume);
        of.map(|status| (status.run(), status.phase, status.ended))
            .collect()
    };
    assert_eq!(
        labelled(&mut fleet),
        [(next, Phase::Held, Some(Ended::Held))]
    );
    fleet.cells[KILLED].held.clear();
    assert_eq!(
        labelled(&mut fleet),
        [(next, Phase::Withdrawn, Some(Ended::Rerun))]
    );
    assert_eq!(labelled(&mut fleet), []);
}

/// A newer run's `Starting` status reaches the agent behind the `Withdrawn` status of the run ahead of it, on a
/// seeded fleet. H0's process for s1 holds, and the agent's turn receives its `Held` status. The hold ends and
/// the process's next incarnation starts: it publishes `Starting` to the volume's cell, and the link side takes
/// it ahead of the agent's turn. The fleet builds no status for the volume in that turn, so it makes the
/// `Withdrawn` status of the older run, whose publication stopped. The turn hands the agent both, in the order
/// the volume published them: the older run's `Withdrawn`, then the newer run's `Starting`.
#[test]
fn a_newer_run_s_starting_status_follows_the_withdrawn_status_of_the_run_ahead_of_it() {
    let config = Config::supervised_kill(1);
    let mut fleet = hosted(&config);
    let first = fleet.start_run(0, KILLED);
    let placement = fleet.cells[KILLED].placement;
    let volume = placement.volume;
    fleet.held(KILLED, 0, volumes::Held::of_restart(None));
    assert_eq!(taken(&mut fleet, 0, volume), [(first, Phase::Held)]);
    fleet.cells[KILLED].held.clear();
    let (_, next, ended, wire) = fleet.start(0, KILLED);
    assert!(next.1 > first.1, "{next:?} follows {first:?}");
    let starting = Status {
        ended,
        ..Status::idle(placement.shard, volume, next, Phase::Starting)
    };
    assert!(wire.link.status.publish(starting));
    assert_eq!(wire.take(), Some(starting));
    assert_eq!(
        taken(&mut fleet, 0, volume),
        [(first, Phase::Withdrawn), (next, Phase::Starting)]
    );
}
