use std::collections::BTreeSet;

use super::ended::{Boot, CASE, Case, Ended, Seen};
use super::*;

const OBSERVE: u64 = 400;
const ROOTS: std::ops::RangeInclusive<u64> = 1..=8;
const FORMS: [Ended; 2] = [Ended::Removed, Ended::Unheld];
const TAKEOVER: [&str; 4] = ["report", "register", "lineage", "report"];
const ORDER: &str =
    "an attach request preceded its attach record or a detach preceded its pair's drop";

struct Row {
    case: Case,
    report: Report,
}

fn armed(config: &Config, case: Case) -> Row {
    use crate::host::fencer::ACQUIRES_UNHELD;
    ACQUIRES_UNHELD.with(|acquires| acquires.set(case.acquires));
    CASE.with(|armed| *armed.borrow_mut() = Some(case));
    let report = run(config);
    let case = CASE.with(|armed| armed.borrow_mut().take());
    ACQUIRES_UNHELD.with(|acquires| acquires.set(false));
    let case = case.expect("the armed case");
    let report = report.unwrap_or_else(|stopped| panic!("{stopped:?}: {:?}", case.trace));
    Row { case, report }
}

fn case_of(ended: Option<Ended>, detach: Option<(usize, u64)>) -> Case {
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

/// `(cell, host, attempts, rounds from the event)`.
fn from_event(case: &Case, seen: &Seen) -> Vec<(usize, u64, u32, u64)> {
    let event = case.event.expect("the case's event");
    (seen.iter())
        .map(|&(cell, host, tries, round)| (cell, host, tries, round - event))
        .collect()
}

fn moves(case: &Case) -> Vec<usize> {
    let owners = |cell: usize| case.owners.iter().filter(|seen| seen.0 == cell).count();
    (0..case.not_live.len())
        .map(|cell| owners(cell) - 1)
        .collect()
}

/// `(shard, host, refusal, commands)` of each takeover.
fn takeovers(report: &Report) -> Vec<(u32, u64, Option<&str>, &[&'static str])> {
    (report.hosts.takeovers.iter())
        .map(|attempt| {
            let refused = attempt.refused.as_deref();
            (attempt.shard, attempt.host, refused, &attempt.commands[..])
        })
        .collect()
}

fn shown(name: &str, root: u64, row: &Row) -> String {
    let (case, report) = (&row.case, &row.report);
    let later: Vec<_> = from_event(case, &case.lives)
        .into_iter()
        .filter(|seen| seen.3 > 0)
        .collect();
    let blockers: Vec<&Vec<String>> = report.shards.iter().map(|shard| &shard.blockers).collect();
    format!(
        "row {name}: root {root} ended {:?} detach {:?}: removed {:?}, refused connects {}, takeovers {:?}, endpoints \
         live behind the event {later:?}, owner changes {:?}, rounds with no live endpoint {:?}, flip requests {:?}, \
         tables {:?}, end {:?}, blockers {blockers:?}, torn {}, alarms {:?}, one owner {:?}, volume kept {:?}, credit \
         {:?}",
        case.ended,
        case.detach,
        case.removed,
        case.refused,
        takeovers(report),
        moves(case),
        case.not_live,
        case.flips,
        case.tables,
        case.end,
        report.duties.torn.len(),
        fired(report),
        report.verdicts.one_owner.rule(),
        report.verdicts.keeps_volume.rule(),
        report.credit().rule(),
    )
}

type Taken = (u32, u64, Option<&'static str>, &'static [&'static str]);

const DONE: &[&str] = &TAKEOVER;
const ONE_REPORT: &[&str] = &["report"];
const UNSETTLED: &str = "a shard reached neither a serving owner with an enrolled standby nor a named blocker within the settle bound";
const UNSCRIPTED: &str = "a tenure's serving duties ended at an exit its scenario does not script";

fn judge(row: &Row, taken: &[Taken], dark: [u32; 6], moved: [usize; 6], alarms: &[&str]) {
    let (case, report) = (&row.case, &row.report);
    let found = takeovers(report);
    let expected: Vec<_> = taken.iter().map(|&(s, h, r, c)| (s, h, r, c)).collect();
    assert_eq!(found, expected, "{:?}", case.trace);
    assert_eq!(case.not_live, dark, "{:?}", case.trace);
    assert_eq!(moves(case), moved);
    assert!(case.flips.iter().all(|&flips| flips == 0));
    assert_eq!(fired(report), rows_of(alarms));
    for verdict in [&report.verdicts.one_owner, &report.verdicts.keeps_volume] {
        assert!(!matches!(verdict, Verdict::Fail(..)), "{verdict:?}");
    }
}

/// The first host owns shards 1 to 3. `None` keeps its registrations at its loss and each standby's takeover
/// completes. Each [`Ended`] form leaves nobody holding, and each takeover refuses `Holder` after its Report #1.
#[test]
fn a_lost_host_s_shards_have_no_tenure_to_the_horizon_where_its_registrations_end_with_it() {
    let held = |refusal, commands| {
        [
            (1, 1004, refusal, commands),
            (2, 1004, refusal, commands),
            (3, 1006, refusal, commands),
        ]
    };
    for root in ROOTS {
        let kept = armed(&Config::reenroll(root), case_of(None, None));
        println!("{}", shown("loss", root, &kept));
        judge(
            &kept,
            &held(None, DONE),
            [21, 21, 21, 0, 0, 0],
            [1, 1, 1, 0, 0, 0],
            &["host-silent"],
        );
        assert!(kept.case.removed.is_empty());
        assert_eq!(kept.report.verdicts.one_owner, Verdict::Pass);
        assert_eq!(
            kept.report.credit(),
            Verdict::Pass,
            "{}",
            kept.report.summary()
        );
        for form in FORMS {
            let row = armed(&Config::reenroll(root), case_of(Some(form), None));
            println!("{}", shown("loss", root, &row));
            let alarms = ["host-silent", "producer-missing", "shard-silent"];
            judge(
                &row,
                &held(Some("Holder"), ONE_REPORT),
                [400, 400, 400, 0, 0, 0],
                [1, 1, 1, 0, 0, 0],
                &alarms,
            );
            let (case, report) = (&row.case, &row.report);
            assert_eq!(case.removed, [(0, true), (1, true), (2, true)]);
            assert_eq!(report.verdicts.one_owner, Verdict::Pass);
            assert_eq!(report.verdicts.keeps_volume, Verdict::Pass);
            let table = match form {
                Ended::Removed => "-[]t0",
                Ended::Unheld => "-[0]t0",
            };
            assert!(
                case.tables[..3].iter().all(|shown| shown == table),
                "{:?}",
                case.tables
            );
            for (at, shard) in report.shards.iter().enumerate() {
                let blockers: &[&str] = if at < 3 { &["Unheld"] } else { &[] };
                assert_eq!(shard.blockers, blockers);
            }
            assert_eq!(report.credit().rule(), Some(UNSETTLED));
        }
    }
}

/// The zone double stops listing the attachment of one serving owner, that tenure's device is gone and its host's
/// connects to the volume refuse. Cell 0's owner host owns three shards and cell 3's owns one.
#[test]
fn a_detached_owner_s_shard_has_no_tenure_to_the_horizon_where_its_registration_ends_with_the_attachment()
 {
    let wide = |refusal, commands| {
        [
            (1, 1004, refusal, commands),
            (2, 1004, None, DONE),
            (3, 1006, None, DONE),
        ]
    };
    for root in ROOTS {
        for lead in [20, 60] {
            for form in [None, Some(Ended::Removed), Some(Ended::Unheld)] {
                let ends = form.is_some();
                let refusal = ends.then_some("Holder");
                let commands = if ends { ONE_REPORT } else { DONE };
                let missing: &[&str] = if ends { &["producer-missing"] } else { &[] };
                let dark = if ends { 399 } else { 21 };

                let row = armed(&Config::settle(root), case_of(form, Some((0, lead))));
                println!("{}", shown("detach", root, &row));
                let alarms = [&["hold-device", "shard-silent"], missing].concat();
                judge(
                    &row,
                    &wide(refusal, commands),
                    [dark, 16, 16, 0, 0, 0],
                    [1, 1, 1, 0, 0, 0],
                    &alarms,
                );
                let end = "listed false entry Some(Attach) enrolled true standby Some(1001)";
                assert_eq!(row.case.end, end);
                detached(&row, ends);

                let row = armed(&Config::settle(root), case_of(form, Some((3, lead))));
                println!("{}", shown("detach", root, &row));
                let stuck: &[&str] = if ends {
                    &[]
                } else {
                    &["enrolling-past-stuck-bound"]
                };
                let alarms = [&["hold-device", "shard-silent"], missing, stuck].concat();
                let dark = if ends { 399 } else { 22 };
                judge(
                    &row,
                    &[(4, 1001, refusal, commands)],
                    [0, 0, 0, dark, 0, 0],
                    [0, 0, 0, 1, 0, 0],
                    &alarms,
                );
                let end = "listed false entry Some(Attach) enrolled true standby None";
                assert_eq!(row.case.end, end);
                detached(&row, ends);
            }
        }
    }
}

fn detached(row: &Row, ends: bool) {
    let (case, report) = (&row.case, &row.report);
    assert_eq!(
        (case.breaks.len(), case.refused),
        (1, 1),
        "{:?}",
        case.trace
    );
    assert_eq!(report.recon.breaks, case.breaks);
    assert_eq!(case.removed.len(), usize::from(ends));
    assert!(case.removed.iter().all(|&(_, held)| held));
    let rules = [Some(ORDER), Some(UNSCRIPTED), Some(UNSETTLED)];
    assert!(
        rules.contains(&report.credit().rule()),
        "{}",
        report.summary()
    );
}

/// The stand-in of `Fleet::ended_acquire` runs 30 or 60 rounds behind the event. Each restart behind it bumps `E`
/// from 6 to 7, and the endpoint is live 17 rounds behind the stand-in.
#[test]
fn a_restart_behind_a_stand_in_for_register_and_acquire_serves_17_rounds_later() {
    let stood = |form, detach, wait| Case {
        acquire: Some(wait),
        ..case_of(Some(form), detach)
    };
    for root in ROOTS {
        for form in FORMS {
            for wait in [30, 60] {
                let row = armed(&Config::reenroll(root), stood(form, None, wait));
                println!("{} {}", shown("exit", root, &row), stand_in(&row.case));
                let (case, report) = (&row.case, &row.report);
                assert_eq!(case.acquired, [(0, 1004), (1, 1004), (2, 1006)]);
                self_arm(case, form);
                let dark = u32::try_from(wait + 17).unwrap();
                assert_eq!(
                    case.not_live,
                    [dark, dark, dark, 0, 0, 0],
                    "{:?}",
                    case.trace
                );
                let lives = from_event(case, &case.lives);
                let later: Vec<_> = lives.iter().filter(|seen| seen.3 > 0).collect();
                let live = wait + 17;
                assert_eq!(
                    later,
                    [
                        &(0, 1004, 7, live),
                        &(1, 1004, 7, live),
                        &(2, 1006, 7, live)
                    ]
                );
                assert_eq!(moves(case), [2, 2, 2, 0, 0, 0]);
                let verdicts = &report.verdicts;
                for verdict in [
                    &verdicts.one_owner,
                    &verdicts.keeps_volume,
                    &verdicts.retained,
                ] {
                    assert_eq!(*verdict, Verdict::Pass, "{}", report.summary());
                }
                assert_eq!(verdicts.settles, Verdict::Pass, "{}", report.summary());
                assert_eq!(report.credit(), Verdict::Unrun(hosts::TAKEOVERS));

                let row = armed(&Config::settle(root), stood(form, Some((3, 20)), wait));
                println!("{} {}", shown("exit", root, &row), stand_in(&row.case));
                let case = &row.case;
                assert_eq!(case.acquired, [(3, 1001)]);
                self_arm(case, form);
                let dark = u32::try_from(wait + 16).unwrap();
                assert_eq!(case.not_live, [0, 0, 0, dark, 0, 0], "{:?}", case.trace);
                let lives = from_event(case, &case.lives);
                let later: Vec<_> = lives.iter().filter(|seen| seen.3 > 0).collect();
                assert_eq!(later, [&(3, 1001, 7, wait + 17)]);
                assert_eq!(moves(case), [0, 0, 0, 2, 0, 0]);
            }
        }
    }
}

fn stand_in(case: &Case) -> String {
    format!(
        "stand-in {:?} commands behind it {:?}",
        case.acquired, case.behind
    )
}

/// Each restart behind the stand-in issues Report #1, the self Preempt-and-Abort and Report #2. The owner's
/// ended-key Preempt follows only when `form` is [`Ended::Unheld`] and `case.detach` is `None`.
fn self_arm(case: &Case, form: Ended) {
    assert_eq!(case.behind.len(), case.acquired.len());
    for commands in &case.behind {
        assert_eq!(
            commands[..3],
            ["report", "preempt", "report"],
            "{:?}",
            case.trace
        );
        let reclaimed: &[&str] = match (form, case.detach) {
            (Ended::Unheld, None) => &["ended"],
            _ => &[],
        };
        assert_eq!(&commands[3..], reclaimed, "{:?}", case.trace);
    }
}

const UNHELD: &[&str] = &["Unheld"];
const PARKED: &[&str] = &["producer-missing"];
const ZONE_RETURN: [&str; 4] = [
    "fresh-held-zone-host",
    "host-silent",
    "need-fresh",
    "shard-silent",
];

/// The restart scenario with no store fault: `member` crashes, or H3 for `None`, and returns `down` rounds later.
fn rebooted(root: u64, boot: Boot, down: u64, member: Option<usize>) -> Row {
    let case = Case {
        boot: Some(boot),
        down: Some(down),
        plain: true,
        member,
        observe: OBSERVE,
        ..Case::default()
    };
    armed(&Config::restart(root, restarting::Cell::Latency), case)
}

/// Holds `row` to its takeovers, to `dark[cell]` rounds with no live endpoint and the blocker `Unheld` exactly on
/// the cells that read [`OBSERVE`] such rounds, and to its alarm rows.
fn settled(row: &Row, taken: &[Taken], dark: &[u32], alarms: &[&str]) {
    let (case, report) = (&row.case, &row.report);
    let expected: Vec<_> = taken.iter().map(|&(s, h, r, c)| (s, h, r, c)).collect();
    assert_eq!(takeovers(report), expected, "{:?}", case.trace);
    assert_eq!(case.not_live, dark, "{:?}", case.trace);
    for (cell, shard) in report.shards.iter().enumerate() {
        let blockers: &[&str] = match u64::from(dark[cell]) == OBSERVE {
            true => UNHELD,
            false => &[],
        };
        assert_eq!(shard.blockers, blockers, "cell {cell}");
        let emptied = case.tables[cell] == "-[]t0";
        assert_eq!(emptied, u64::from(dark[cell]) == OBSERVE, "cell {cell}");
    }
    assert!(case.flips.iter().all(|&flips| flips == 0));
    assert_eq!(fired(report), rows_of(alarms));
    for verdict in [&report.verdicts.one_owner, &report.verdicts.keeps_volume] {
        assert!(!matches!(verdict, Verdict::Fail(..)), "{verdict:?}");
    }
}

/// H3 owns shard 4 and returns under a new boot 2 rounds after its crash, ahead of any suspicion. With its
/// registration kept through the boot its restart serves 18 rounds behind the crash. With the registration ended at
/// the crash or at the return, the restart refuses `Unheld`, no takeover starts and the shard has no live endpoint
/// for the [`OBSERVE`] rounds read.
#[test]
fn a_rebooted_owner_s_shard_has_no_tenure_where_its_registration_ends_at_the_boot() {
    for root in ROOTS {
        let kept = rebooted(root, Boot::Kept, 2, None);
        println!("{}", shown("reboot", root, &kept));
        settled(&kept, &[], &[0, 0, 0, 18, 0, 0], &[]);
        assert!(kept.case.boots.is_empty());
        for boot in [Boot::Return, Boot::Crash] {
            let ended = rebooted(root, boot, 2, None);
            println!("{}", shown("reboot", root, &ended));
            settled(&ended, &[], &[0, 0, 0, 400, 0, 0], PARKED);
            assert_eq!(ended.case.removed, [(3, true)]);
        }
    }
}

/// H0 owns shards 1 to 3. Its reboot moves all three as H3's moves one.
#[test]
fn a_rebooted_host_s_three_shards_have_no_tenure_where_its_registrations_end_at_the_boot() {
    for root in ROOTS {
        let kept = rebooted(root, Boot::Kept, 2, Some(0));
        settled(&kept, &[], &[18, 18, 18, 0, 0, 0], &[]);
        for boot in [Boot::Return, Boot::Crash] {
            let ended = rebooted(root, boot, 2, Some(0));
            println!("{}", shown("reboot of three", root, &ended));
            settled(&ended, &[], &[400, 400, 400, 0, 0, 0], PARKED);
            assert_eq!(ended.case.removed, [(0, true), (1, true), (2, true)]);
        }
    }
}

/// H3 stays down 100 rounds. Its standby's takeover writes the record 5 rounds behind the crash. A registration that
/// stands until then is preempted and the shard serves 21 rounds behind the crash, as with the registration kept. One
/// that ends 4 rounds behind the crash or sooner leaves the takeover's Report #1 with nobody holding: it refuses
/// `Holder`, and the shard has no live endpoint for the rounds read.
#[test]
fn a_takeover_serves_only_where_it_preempts_ahead_of_the_end_of_the_registration() {
    let done: &[Taken] = &[(4, 1001, None, DONE)];
    let refused: &[Taken] = &[(4, 1001, Some("Holder"), ONE_REPORT)];
    for root in ROOTS {
        for boot in [Boot::Kept, Boot::Return, Boot::After(5), Boot::After(40)] {
            let row = rebooted(root, boot, 100, None);
            settled(&row, done, &[0, 0, 0, 21, 0, 0], &[]);
            assert!(row.case.removed.is_empty(), "{boot:?}");
        }
        for boot in [Boot::Crash, Boot::After(1), Boot::After(4)] {
            let row = rebooted(root, boot, 100, None);
            println!("{}", shown("reboot under a takeover", root, &row));
            settled(&row, refused, &[0, 0, 0, 400, 0, 0], PARKED);
            assert_eq!(row.case.removed, [(3, true)], "{boot:?}");
        }
    }
}

/// Every host of zone 1 stops and returns. With the registrations kept each of the zone's six shards serves 76
/// rounds behind the stop. With them ended at the stop or at the return, each restart refuses `Unheld` and none of
/// the six has a live endpoint for the rounds read; the two shards of the other zone serve throughout.
#[test]
fn a_returned_zone_s_shards_have_no_tenure_where_the_registrations_end_at_the_boots() {
    for root in ROOTS {
        let case = |boot| Case {
            boot: Some(boot),
            observe: OBSERVE,
            ..Case::default()
        };
        let kept = armed(&Config::zone_loss(root), case(Boot::Kept));
        settled(&kept, &[], &[76, 76, 76, 76, 76, 76, 0, 0], &ZONE_RETURN);
        for boot in [Boot::Return, Boot::Crash] {
            let ended = armed(&Config::zone_loss(root), case(boot));
            println!("{}", shown("zone return", root, &ended));
            let mut alarms = ZONE_RETURN.to_vec();
            alarms.extend_from_slice(PARKED);
            settled(&ended, &[], &[400, 400, 400, 400, 400, 400, 0, 0], &alarms);
            assert_eq!(ended.case.removed.len(), 6);
        }
    }
}

/// The stand-in of `Fleet::ended_acquire` runs 30 rounds behind H3's crash: the restart behind it serves 17 rounds
/// later.
#[test]
fn a_restart_behind_the_stand_in_serves_17_rounds_later_behind_a_reboot() {
    for root in ROOTS {
        for boot in [Boot::Return, Boot::Crash] {
            let case = Case {
                boot: Some(boot),
                down: Some(2),
                plain: true,
                acquire: Some(30),
                observe: OBSERVE,
                ..Case::default()
            };
            let row = armed(&Config::restart(root, restarting::Cell::Latency), case);
            println!("{}", shown("stand-in behind a reboot", root, &row));
            assert_eq!(row.case.not_live, [0, 0, 0, 47, 0, 0]);
            let mut later = from_event(&row.case, &row.case.lives);
            later.retain(|seen| seen.3 > 0);
            assert_eq!(later, [(3, 1004, 6, 47)]);
            assert_eq!(row.case.acquired, [(3, 1004)]);
        }
    }
}

/// [`rebooted`] with each restart's fencer offering the unheld arm's Acquire.
fn reacquiring(root: u64, boot: Boot, down: u64, member: Option<usize>) -> Row {
    let case = Case {
        boot: Some(boot),
        down: Some(down),
        plain: true,
        member,
        acquires: true,
        observe: OBSERVE,
        ..Case::default()
    };
    armed(&Config::restart(root, restarting::Cell::Latency), case)
}

/// H3 and H0 return 2 rounds after their crash with their registrations ended at the crash or at the return. Each
/// restart takes the unheld arm, and each shard serves 18 rounds behind the crash, the count
/// [`a_rebooted_owner_s_shard_has_no_tenure_where_its_registration_ends_at_the_boot`] reads with the registration
/// kept.
#[test]
fn a_rebooted_owner_s_restart_acquires_the_unheld_reservation_and_serves_18_rounds_behind_the_crash()
 {
    for root in ROOTS {
        for boot in [Boot::Return, Boot::Crash] {
            let one = reacquiring(root, boot, 2, None);
            println!("{}", shown("reboot, acquiring", root, &one));
            settled(&one, &[], &[0, 0, 0, 18, 0, 0], &[]);
            assert_eq!(one.case.removed, [(3, true)]);
            let mut later = from_event(&one.case, &one.case.lives);
            later.retain(|seen| seen.3 > 0);
            assert_eq!(later, [(3, 1004, 6, 18)]);
            let three = reacquiring(root, boot, 2, Some(0));
            settled(&three, &[], &[18, 18, 18, 0, 0, 0], &[]);
            assert_eq!(three.case.removed, [(0, true), (1, true), (2, true)]);
        }
    }
}

/// H3 and H0 stay down 100 rounds with their registrations ended at the crash or 1 or 4 rounds behind it. Each
/// standby's takeover writes the record, reads Report #1 with nobody holding and issues no further command; the
/// restart behind it takes the unheld arm at the next attempt, and each shard serves 21 rounds behind the crash, the
/// count [`a_takeover_serves_only_where_it_preempts_ahead_of_the_end_of_the_registration`] reads for a preempted
/// registration.
#[test]
fn a_takeover_behind_an_ended_registration_serves_through_its_restart_s_unheld_arm() {
    let one: &[Taken] = &[(4, 1001, None, ONE_REPORT)];
    let three: &[Taken] = &[
        (1, 1004, None, ONE_REPORT),
        (2, 1004, None, ONE_REPORT),
        (3, 1006, None, ONE_REPORT),
    ];
    for root in ROOTS {
        for boot in [Boot::Crash, Boot::After(1), Boot::After(4)] {
            let row = reacquiring(root, boot, 100, None);
            println!("{}", shown("takeover, acquiring", root, &row));
            settled(&row, one, &[0, 0, 0, 21, 0, 0], &[]);
            assert_eq!(row.case.removed, [(3, true)], "{boot:?}");
            let mut later = from_event(&row.case, &row.case.lives);
            later.retain(|seen| seen.3 > 0);
            assert_eq!(later, [(3, 1001, 7, 21)], "{boot:?}");
            let row = reacquiring(root, boot, 100, Some(0));
            settled(&row, three, &[21, 21, 21, 0, 0, 0], &[]);
        }
        let preempted = reacquiring(root, Boot::After(5), 100, None);
        settled(
            &preempted,
            &[(4, 1001, None, DONE)],
            &[0, 0, 0, 21, 0, 0],
            &[],
        );
    }
}

/// Every host of zone 1 stops and returns with its registrations ended at the stop or at the return. Each of the
/// zone's six restarts takes the unheld arm and each shard serves 76 rounds behind the stop, the count
/// [`a_returned_zone_s_shards_have_no_tenure_where_the_registrations_end_at_the_boots`] reads with the
/// registrations kept, and the run passes the fleet's judgment.
#[test]
fn a_returned_zone_s_restarts_acquire_the_unheld_reservations_and_serve_76_rounds_behind_the_stop()
{
    for root in ROOTS {
        for boot in [Boot::Return, Boot::Crash] {
            let case = Case {
                boot: Some(boot),
                acquires: true,
                observe: OBSERVE,
                ..Case::default()
            };
            let row = armed(&Config::zone_loss(root), case);
            println!("{}", shown("zone return, acquiring", root, &row));
            settled(&row, &[], &[76, 76, 76, 76, 76, 76, 0, 0], &ZONE_RETURN);
            assert_eq!(row.case.removed.len(), 6);
            assert_eq!(row.report.credit().rule(), None);
        }
    }
}
