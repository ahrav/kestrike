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

const HANDED_AT: usize = hosts::HANDED;
const H0: u64 = 1001;
const S3: u32 = HANDED_AT as u32 + 1;
const HELD_BY_TARGET: &str = "5[5]t2";
const HELD_BY_OUTGOING: &str = "0[0]t2";
const EMPTIED: &str = "-[]t0";
const LINEAGE: [&str; 3] = ["report", "register", "lineage"];
const ACQUIRED: [&str; 3] = ["report", "register", "acquire"];
const NO_TENURE: [&str; 3] = ["producer-missing", "shard-silent", "wave-halted"];

/// Runs `config`, a planned handoff, and reads its steps from the transfer's commit on. `Some(lead)` removes the
/// outgoing host's registration from the handed volume's table `lead` rounds after the commit.
fn handed(config: &Config, boot: Option<u64>, acquires: bool) -> Row {
    let case = Case {
        handed: Some(boot),
        acquires,
        observe: OBSERVE,
        ..Case::default()
    };
    armed(config, case)
}

/// The planned handoff with a crash of H0 once `lead` rounds passed since the commit. H0 returns `down` rounds
/// after the crash, and `boot` says when its registrations leave every table.
fn rolled(root: u64, lead: u64, boot: Boot, down: u64, acquires: bool) -> Row {
    let case = Case {
        handed: Some(Some(lead)),
        whole: Some(down),
        boot: Some(boot),
        acquires,
        observe: OBSERVE,
        ..Case::default()
    };
    armed(&Config::planned_handoff(root), case)
}

/// The rounds from the transfer's commit to `round`.
fn from_commit(row: &Row, round: Option<u64>) -> Option<u64> {
    let commit = row.case.signals.commit.expect("the transfer's commit");
    round.map(|round| round - commit)
}

fn gate_end(report: &Report) -> (crate::failover::rollout::State, Option<&str>) {
    let (_, _, state, reason) = report.waves.states.last().expect("a gate state");
    (*state, reason.as_deref())
}

/// Holds `row` to a handed shard with no tenure for the [`OBSERVE`] rounds read: the target's one Report, the
/// emptied table, the blocker `Unheld`, no flip request and no release of the transfer.
fn no_tenure(row: &Row, name: &str) {
    let (case, report) = (&row.case, &row.report);
    let signals = case.signals;
    let later = [
        signals.preempt,
        signals.acquire,
        signals.live,
        signals.released,
    ];
    assert_eq!(later, [None; 4], "{name}: {signals:?}");
    assert_eq!(case.not_live[HANDED_AT], OBSERVE as u32, "{name}");
    assert_eq!(case.tables[HANDED_AT], EMPTIED, "{name}");
    assert_eq!(report.shards[HANDED_AT].blockers, UNHELD, "{name}");
    assert!(case.flips.iter().all(|&flips| flips == 0), "{name}");
    assert_eq!(report.credit().rule(), Some(UNSETTLED), "{name}");
    for verdict in [&report.verdicts.one_owner, &report.verdicts.keeps_volume] {
        assert!(!matches!(verdict, Verdict::Fail(..)), "{name}: {verdict:?}");
    }
}

/// On each root the fleet ends the outgoing tenure in the round the transfer commits or the next, and the target's
/// lineage preempt lands 2 or 3 rounds after the commit, with its Report #1 in the same round. Until that preempt
/// the handed volume's reservation is the outgoing host's, with no owner process of that host on the volume. The
/// loop reads the outgoing owner's exit `withdrawn` no later than one round after the commit. The target is the
/// live endpoint 16 rounds after its preempt, the loop reads its recovery 2 rounds later, and the gate releases the
/// transfer 28 rounds after the preempt.
#[test]
fn a_planned_handoff_s_outgoing_owner_stops_ahead_of_its_target_s_preempt() {
    use crate::failover::report::ExitStatus;
    for root in ROOTS {
        let row = handed(&Config::planned_handoff(root), None, false);
        let signals = row.case.signals;
        let commit = signals.commit.expect("the transfer's commit");
        let stopped = from_commit(&row, signals.stopped).expect("the outgoing tenure's end");
        let preempt = from_commit(&row, signals.preempt).expect("the target's preempt");
        assert!(
            stopped <= 1 && (2..=3).contains(&preempt),
            "root {root}: {signals:?}"
        );
        assert_eq!(from_commit(&row, signals.command), Some(preempt));
        assert_eq!(signals.acquire, None);
        assert_eq!(from_commit(&row, signals.live), Some(preempt + 16));
        assert_eq!(from_commit(&row, signals.recovered), Some(preempt + 18));
        assert_eq!(from_commit(&row, signals.released), Some(preempt + 28));
        let mut exits = row.report.waves.exits.iter();
        let withdrawn = exits.find(|(.., status)| *status == ExitStatus::Withdrawn);
        let (read, ..) = withdrawn.expect("a report with the exit withdrawn");
        assert!(*read <= commit + 1, "root {root}: {read} against {commit}");
        assert_eq!(u64::from(row.case.not_live[HANDED_AT]), preempt + 16);
        assert_eq!(row.case.behind[0], LINEAGE);
        assert_eq!(row.case.tables[HANDED_AT], HELD_BY_TARGET);
        assert!(row.report.shards[HANDED_AT].blockers.is_empty());
        assert_eq!(row.report.credit().rule(), None);
        assert_eq!(fired(&row.report), rows_of(&["shard-silent"]));
    }
}

/// A boot of the outgoing host's instance ends its registration with no command. Laid ahead of the target's
/// preempt, it leaves the target's Report #1 with nobody holding: the target's restart refuses `Unheld` behind its
/// one Report, no flip is requested, the handed shard has no live endpoint for the [`OBSERVE`] rounds read and
/// every other shard keeps its endpoint. The gate releases nothing and halts at its progress bound. Laid at the
/// round of the preempt or later, the boot changes no reading of the handoff.
#[test]
fn a_boot_of_the_outgoing_host_ahead_of_the_target_s_preempt_leaves_the_handed_shard_with_no_tenure()
 {
    use crate::failover::rollout::State;
    for root in ROOTS {
        let config = Config::planned_handoff(root);
        let plain = handed(&config, None, false);
        let preempt = from_commit(&plain, plain.case.signals.preempt).expect("the preempt");
        for boot in 0..=4 {
            let name = format!("root {root} boot {boot}");
            let row = handed(&config, Some(boot), false);
            let signals = row.case.signals;
            assert_eq!(from_commit(&row, signals.boot), Some(boot), "{name}");
            assert_eq!(signals.command, plain.case.signals.command, "{name}");
            if boot >= preempt {
                let same = super::ended::Signals {
                    boot: None,
                    ..signals
                };
                assert_eq!(same, plain.case.signals, "{name}");
                assert_eq!(row.case.not_live, plain.case.not_live, "{name}");
                assert_eq!(row.case.tables, plain.case.tables, "{name}");
                assert_eq!(row.case.removed, [], "{name}");
                continue;
            }
            no_tenure(&row, &name);
            assert_eq!(row.case.removed, [(HANDED_AT, true)], "{name}");
            assert_eq!(row.case.behind[0], ONE_REPORT, "{name}");
            assert_eq!(signals.recovered, None, "{name}");
            for (cell, dark) in row.case.not_live.iter().enumerate() {
                assert_eq!(*dark == 0, cell != HANDED_AT, "{name}: cell {cell}");
            }
            assert_eq!(fired(&row.report), rows_of(&NO_TENURE), "{name}");
            let end = gate_end(&row.report);
            assert_eq!(end, (State::Halted, Some("ProgressUnverified")), "{name}");
        }
    }
}

/// With the restart's fencer offering the Acquire, the target behind a boot that preceded its preempt issues
/// Report #1, a Register and an Acquire in the round its preempt lands in the plain run, and every later reading
/// equals the plain run's: the live endpoint, the gate's release, the rounds with no live endpoint and the alarms.
#[test]
fn the_unheld_arm_takes_the_handed_shard_behind_a_boot_ahead_of_the_target_s_preempt() {
    for root in ROOTS {
        let config = Config::planned_handoff(root);
        let plain = handed(&config, None, false);
        let preempt = plain.case.signals.preempt.expect("the preempt");
        let lead = from_commit(&plain, Some(preempt)).expect("the preempt");
        for boot in 0..=2 {
            let name = format!("root {root} boot {boot}");
            let row = handed(&config, Some(boot), true);
            let signals = row.case.signals;
            let (acquire, lineage, commands) = match boot < lead {
                true => (Some(preempt), None, ACQUIRED),
                false => (None, Some(preempt), LINEAGE),
            };
            assert_eq!(
                (signals.acquire, signals.preempt),
                (acquire, lineage),
                "{name}"
            );
            assert_eq!(row.case.behind[0], commands, "{name}");
            assert_eq!(signals.live, plain.case.signals.live, "{name}");
            assert_eq!(signals.released, plain.case.signals.released, "{name}");
            assert_eq!(row.case.not_live, plain.case.not_live, "{name}");
            assert_eq!(row.case.tables, plain.case.tables, "{name}");
            assert_eq!(fired(&row.report), fired(&plain.report), "{name}");
            assert_eq!(row.report.credit().rule(), None, "{name}");
        }
    }
}

/// In the cell whose target dies behind the committed transfer, no preempt comes for 31 rounds: the outgoing
/// host's registration holds the volume until that host, designated standby again, takes the shard back, and the
/// shard has no live endpoint for 47 rounds. A boot of the outgoing host's instance anywhere in those 31 rounds
/// leaves its takeover's Report with nobody holding: the takeover refuses `Holder` behind its committed write, the
/// restart behind it refuses `Unheld`, and the shard has no live endpoint for the [`OBSERVE`] rounds read. With
/// the restart's fencer offering the Acquire the same rows read as the cell with no boot.
#[test]
fn a_dying_target_leaves_the_outgoing_host_s_registration_holding_until_that_host_takes_the_shard_back()
 {
    use super::handoff_faults::HandoffFault;
    for root in ROOTS {
        let config = Config::handoff_fault(root, HandoffFault::TargetDies);
        let plain = handed(&config, None, false);
        let signals = plain.case.signals;
        assert_eq!(
            from_commit(&plain, signals.preempt),
            Some(31),
            "root {root}"
        );
        assert_eq!(plain.case.behind[0], ["report", "report", "preempt"]);
        assert_eq!(plain.case.not_live[HANDED_AT], 47);
        assert_eq!(plain.case.tables[HANDED_AT], HELD_BY_OUTGOING);
        assert_eq!(takeovers(&plain.report), [(S3, H0, None, ONE_REPORT)]);
        for boot in [0, 12, 25] {
            let name = format!("root {root} boot {boot}");
            let row = handed(&config, Some(boot), false);
            no_tenure(&row, &name);
            assert_eq!(row.case.behind[0], ["report", "report"], "{name}");
            let refused = [(S3, H0, Some("Holder"), ONE_REPORT)];
            assert_eq!(takeovers(&row.report), refused, "{name}");
            let row = handed(&config, Some(boot), true);
            let acquired = ["report", "report", "register", "acquire"];
            assert_eq!(row.case.behind[0], acquired, "{name}");
            assert_eq!(
                from_commit(&row, row.case.signals.acquire),
                Some(31),
                "{name}"
            );
            assert_eq!(row.case.not_live, plain.case.not_live, "{name}");
            assert_eq!(row.case.tables, plain.case.tables, "{name}");
            assert_eq!(row.report.credit().rule(), None, "{name}");
        }
    }
}

/// H0 crashes whole once the gate released the transfer of shard 3, and returns. The handed shard reads as in the
/// run with no crash in every form: its reservation is the target's, and no registration of H0 stands on its
/// volume. H0's two other shards, which no handoff moved, have no live endpoint from the crash to the end of the
/// rounds read where H0's registrations end at the crash, or at a return that comes ahead of their standby's
/// preempt. They serve again where the registrations stand through the boot, or stand until that preempt.
#[test]
fn a_boot_behind_the_gate_s_release_ends_the_outgoing_host_s_unhanded_shards_and_not_the_handed_one()
 {
    for root in ROOTS {
        let plain = handed(&Config::planned_handoff(root), None, false);
        let forms = [
            (Boot::Crash, 2, false),
            (Boot::Crash, 20, false),
            (Boot::Return, 2, false),
            (Boot::Kept, 2, true),
            (Boot::Return, 20, true),
        ];
        for (boot, down, serves) in forms {
            let name = format!("root {root} {boot:?} down {down}");
            let row = rolled(root, 40, boot, down, false);
            let signals = row.case.signals;
            let crash = signals.crash.expect("H0's crash");
            assert!(
                signals.released.is_some_and(|released| released < crash),
                "{name}"
            );
            assert_eq!(signals.released, plain.case.signals.released, "{name}");
            assert_eq!(
                row.case.not_live[HANDED_AT], plain.case.not_live[HANDED_AT],
                "{name}"
            );
            assert_eq!(row.case.tables[HANDED_AT], HELD_BY_TARGET, "{name}");
            assert!(row.report.shards[HANDED_AT].blockers.is_empty(), "{name}");
            let since = from_commit(&row, Some(crash)).expect("the crash");
            for cell in [0, 1] {
                let dark = u64::from(row.case.not_live[cell]);
                let blockers = &row.report.shards[cell].blockers;
                match serves {
                    true => {
                        assert!(dark < 30, "{name}: cell {cell} {dark}");
                        assert_ne!(row.case.tables[cell], EMPTIED, "{name}: cell {cell}");
                        assert!(blockers.is_empty(), "{name}: cell {cell}");
                    }
                    false => {
                        assert_eq!(dark, OBSERVE - since, "{name}: cell {cell}");
                        assert_eq!(row.case.tables[cell], EMPTIED, "{name}: cell {cell}");
                        assert_eq!(*blockers, UNHELD, "{name}: cell {cell}");
                    }
                }
            }
            assert!(row.case.flips.iter().all(|&flips| flips == 0), "{name}");
        }
    }
}

/// H0 crashes whole one round after the transfer's commit, ahead of the target's preempt, with its registrations
/// ended at the crash, and returns 2 rounds later. All three of its shards then have no live endpoint to the end
/// of the rounds read: the handed one by the target's refused restart, the two others by H0's own. With each
/// restart's fencer offering the Acquire all three serve again inside 30 rounds.
#[test]
fn a_boot_inside_the_handoff_s_interval_ends_the_handed_shard_with_the_host_s_other_shards() {
    for root in ROOTS {
        let name = format!("root {root}");
        let row = rolled(root, 1, Boot::Crash, 2, false);
        let signals = row.case.signals;
        let crash = signals.crash.expect("H0's crash");
        assert_eq!(from_commit(&row, Some(crash)), Some(1), "{name}");
        assert_eq!((signals.preempt, signals.released), (None, None), "{name}");
        assert_eq!(row.case.not_live[HANDED_AT], OBSERVE as u32, "{name}");
        for cell in [0, 1, HANDED_AT] {
            assert_eq!(row.case.tables[cell], EMPTIED, "{name}: cell {cell}");
            assert_eq!(
                row.report.shards[cell].blockers, UNHELD,
                "{name}: cell {cell}"
            );
            assert!(
                u64::from(row.case.not_live[cell]) >= OBSERVE - 1,
                "{name}: cell {cell}"
            );
        }
        let row = rolled(root, 1, Boot::Crash, 2, true);
        for cell in [0, 1, HANDED_AT] {
            assert_ne!(row.case.tables[cell], EMPTIED, "{name}: cell {cell}");
            assert!(
                row.report.shards[cell].blockers.is_empty(),
                "{name}: cell {cell}"
            );
            assert!(row.case.not_live[cell] < 30, "{name}: cell {cell}");
        }
    }
}

/// The planned handoff with H0's two other shards handed off behind it, each once the gate admitted the one
/// before, and then, for `Some((boot, down))`, a crash of H0 no sooner than 5 rounds after the last release.
fn drained(root: u64, boot: Option<(Boot, u64)>) -> Row {
    let case = Case {
        handed: Some(boot.map(|_| 5)),
        whole: boot.map(|(_, down)| down),
        boot: boot.map(|(boot, _)| boot),
        drain: vec![0, 1],
        observe: 4 * OBSERVE,
        ..Case::default()
    };
    armed(&Config::planned_handoff(root), case)
}

/// The controller hands off all three shards H0 owns, one request a tick for the next shard until the gate admits
/// it. The gate admits each in the round it released the one before, 60 rounds apart, and each shard has no live
/// endpoint for the 18 or 19 rounds of its own handoff. H0 then crashes whole behind the last release and
/// returns. Whether its registrations stand through the boot, end at the crash or end at the return, and whether
/// it is down 2 rounds or 40, every reading equals the drain with no crash: no shard loses its endpoint, no table
/// changes, no takeover starts and nothing is flipped. The same boot with no handoff ahead of it ends all three
/// shards (`a_rebooted_host_s_three_shards_have_no_tenure_where_its_registrations_end_at_the_boot`).
#[test]
fn a_host_whose_shards_were_all_handed_off_boots_with_no_shard_losing_its_endpoint() {
    const H4: u64 = 1004;
    const H5: u64 = 1006;
    for root in ROOTS {
        let plain = drained(root, None);
        let log = &plain.report.waves;
        let moved: Vec<(u32, u64, u64)> = (log.transfers.iter())
            .map(|transfer| (transfer.shard, transfer.from, transfer.to))
            .collect();
        assert_eq!(
            moved,
            [(S3, H0, H5), (1, H0, H4), (2, H0, H4)],
            "root {root}"
        );
        let released: Vec<u64> = log.released.iter().map(|row| row.round).collect();
        assert_eq!(released.len(), 3, "root {root}");
        for (next, before) in log.transfers[1..].iter().zip(&released) {
            assert_eq!(next.round, *before, "root {root}");
        }
        assert_eq!(
            (released[1] - released[0], released[2] - released[1]),
            (60, 60)
        );
        for cell in [0, 1, HANDED_AT] {
            assert!(
                (18..=19).contains(&plain.case.not_live[cell]),
                "root {root}"
            );
        }
        assert_eq!(plain.case.not_live[3..], [0, 0, 0], "root {root}");
        let forms = [
            (Boot::Kept, 2),
            (Boot::Crash, 2),
            (Boot::Crash, 40),
            (Boot::Return, 2),
        ];
        for (boot, down) in forms {
            let name = format!("root {root} {boot:?} down {down}");
            let row = drained(root, Some((boot, down)));
            let crash = row.case.signals.crash.expect("H0's crash");
            assert!(crash > released[2], "{name}");
            assert_eq!(
                row.case.boots.len(),
                usize::from(boot != Boot::Kept),
                "{name}"
            );
            assert_eq!(row.case.removed, [], "{name}");
            assert_eq!(row.case.not_live, plain.case.not_live, "{name}");
            assert_eq!(row.case.tables, plain.case.tables, "{name}");
            assert_eq!(
                row.report.waves.released, plain.report.waves.released,
                "{name}"
            );
            assert!(
                row.report
                    .shards
                    .iter()
                    .all(|shard| shard.blockers.is_empty()),
                "{name}"
            );
            assert!(row.case.flips.iter().all(|&flips| flips == 0), "{name}");
            assert_eq!(takeovers(&row.report), [], "{name}");
        }
    }
}

/// What a run's sealed records show for `cells`: each fired row with its severity and the round of its first firing
/// from the case's event, and of the reports `host` sealed from the event on, their count, the count that carry a
/// recovery check on an entry of the cells' shards, and each such entry's `phase/withdrawal/flip/check`.
struct Pages {
    fired: std::collections::BTreeMap<String, (&'static str, i64)>,
    reports: usize,
    checked: usize,
    entries: BTreeSet<String>,
}

fn pages(row: &Row, cells: &[usize], host: u64) -> Pages {
    use crate::failover::report::alarm_tests::Input;
    let catalog = crate::failover::report::alarm_tests::catalog();
    let (inputs, refused) = alarms::inputs(&row.report.alarm_log);
    assert_eq!(refused, 0, "a sealed record the production readers refuse");
    let event = row.case.event.expect("the case's event") as i64;
    let from_event = |at_us: u64| (at_us / ROUND_US) as i64 - event;
    let mut fired = std::collections::BTreeMap::new();
    for alarm in alarms::fired(&catalog, &inputs) {
        let first = fired
            .entry(alarm.row.clone())
            .or_insert((alarm.severity, i64::MAX));
        first.1 = first.1.min(from_event(alarm.at_us));
    }
    let shards: Vec<u64> = cells.iter().map(|&cell| cell as u64 + 1).collect();
    let label = |value: &serde_json::Value| value.as_str().unwrap_or("-").to_owned();
    let (mut reports, mut checked, mut entries) = (0, 0, BTreeSet::new());
    for input in &inputs {
        let Input::Record {
            at_us,
            source: "report",
            view,
        } = input
        else {
            continue;
        };
        if from_event(*at_us) < 0 || view["writer"]["host"].as_u64() != Some(host) {
            continue;
        }
        reports += 1;
        let listed = view["entries"].as_array().expect("the report's entries");
        let own: Vec<_> = (listed.iter())
            .filter(|entry| entry["shard"].as_u64().is_some_and(|s| shards.contains(&s)))
            .collect();
        checked += usize::from(
            own.iter()
                .any(|entry| !entry["recovery"]["check"].is_null()),
        );
        for entry in own {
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
        reports,
        checked,
        entries,
    }
}

/// The rows of `pages` with their severities, and the rounds of the first firing of each row of `timed`.
fn fired_as(pages: &Pages, rows: &[(&str, &'static str)], timed: &[(&str, &[i64])], name: &str) {
    let found: Vec<(&str, &str)> = (pages.fired.iter())
        .map(|(row, (severity, _))| (row.as_str(), *severity))
        .collect();
    assert_eq!(found, rows, "{name}");
    for (row, rounds) in timed {
        let first = pages.fired[*row].1;
        assert!(
            rounds.contains(&first),
            "{name}: {row} first fired at {first}"
        );
    }
}

const TICKET: &str = "ticket";
const PAGE: &str = "page";
/// A parked restart's entry under the parked status: `phase/withdrawal/flip/check`.
const PARKED_UNHELD: &str = "parked/-/false/unheld";

/// The restart scenario of [`rebooted`] with the registrations ended at the crash, under a restart grace of `grace`
/// rounds where one is named, read for `observe` rounds, with the parked status where `publishes`.
fn parked(
    root: u64,
    member: Option<usize>,
    (grace, observe): (Option<u64>, u64),
    publishes: bool,
) -> Row {
    let case = Case {
        boot: Some(Boot::Crash),
        down: Some(2),
        plain: true,
        member,
        grace,
        publishes,
        observe,
        ..Case::default()
    };
    armed(&Config::restart(root, restarting::Cell::Latency), case)
}

/// H3's restart behind its boot refuses `Unheld` and parks. Its host seals 40 reports in the 400 rounds read, none
/// with an entry of the shard, and the catalog's one row over the run is the ticket `producer-missing`, 22 rounds
/// behind the crash: `hold-no-holder` reads an entry's recovery check, and no entry carries one. Where the parked
/// restart publishes a parked status with its refusal, each of the 40 reports carries the entry, the page
/// `hold-no-holder` fires at the first report, 2 rounds behind the crash, and `producer-missing` fires in no row.
/// The shard has no live endpoint in either form.
#[test]
fn a_restart_parked_on_an_unheld_reservation_raises_a_ticket_and_the_parked_status_raises_its_page()
{
    for root in ROOTS {
        let silent = parked(root, None, (None, OBSERVE), false);
        let read = pages(&silent, &[3], 1004);
        fired_as(
            &read,
            &[("producer-missing", TICKET)],
            &[("producer-missing", &[22])],
            "silent",
        );
        assert_eq!((read.reports, read.checked), (40, 0));
        assert!(read.entries.is_empty(), "{:?}", read.entries);
        settled(&silent, &[], &[0, 0, 0, 400, 0, 0], PARKED);

        let published = parked(root, None, (None, OBSERVE), true);
        let read = pages(&published, &[3], 1004);
        fired_as(
            &read,
            &[("hold-no-holder", PAGE)],
            &[("hold-no-holder", &[2])],
            "published",
        );
        assert_eq!((read.reports, read.checked), (40, 40));
        assert_eq!(read.entries, rows_of(&[PARKED_UNHELD]));
        assert_eq!(published.case.not_live, [0, 0, 0, 400, 0, 0]);
        assert_eq!(takeovers(&published.report), []);
        // The fleet's host oracle holds a parked restart to publishing no status, and the run reads that rule.
        assert_eq!(published.report.credit().rule(), Some(hosts::PARKED_STATUS));
    }
}

/// Under a restart grace of 100 rounds, read for 600. The parked restart's silence drops its host's health bit once
/// the grace passed, and the named standby's takeover writes the record and refuses `Holder` at its Report #1: the
/// record names a new owner, both hosts park, and the one row over the run is `producer-missing`. H0's reboot
/// moves its three shards the same way. Under the parked status the health bit stays true, no takeover starts and
/// no record moves.
#[test]
fn past_the_restart_grace_a_silent_park_moves_the_record_to_a_standby_that_serves_nothing() {
    let (grace, one, three): (_, &[usize], &[usize]) = ((Some(100), 600), &[3], &[0, 1, 2]);
    let refused = |shard, host| (shard, host, Some("Holder"), ONE_REPORT);
    for root in ROOTS {
        let silent = parked(root, None, grace, false);
        assert_eq!(takeovers(&silent.report), [refused(4, 1001)]);
        assert_eq!(moves(&silent.case), [0, 0, 0, 1, 0, 0]);
        assert_eq!(silent.case.not_live, [0, 0, 0, 600, 0, 0]);
        let read = pages(&silent, one, 1004);
        fired_as(&read, &[("producer-missing", TICKET)], &[], "silent");
        assert_eq!(read.checked, 0);

        let silent = parked(root, Some(0), grace, false);
        let taken = [refused(1, 1004), refused(2, 1004), refused(3, 1006)];
        assert_eq!(takeovers(&silent.report), taken);
        assert_eq!(moves(&silent.case), [1, 1, 1, 0, 0, 0]);
        let read = pages(&silent, three, 1001);
        fired_as(
            &read,
            &[("producer-missing", TICKET)],
            &[],
            "silent, three shards",
        );
        assert_eq!(read.checked, 0);

        for (member, cells, host, dark) in [
            (None, one, 1004, [0, 0, 0, 600, 0, 0]),
            (Some(0), three, 1001, [600, 600, 600, 0, 0, 0]),
        ] {
            let published = parked(root, member, grace, true);
            assert_eq!(takeovers(&published.report), []);
            assert_eq!(moves(&published.case), [0; 6]);
            assert_eq!(published.case.not_live, dark);
            let read = pages(&published, cells, host);
            fired_as(
                &read,
                &[("hold-no-holder", PAGE)],
                &[("hold-no-holder", &[2])],
                "published",
            );
            assert_eq!((read.reports, read.checked), (60, 60));
            assert_eq!(read.entries, rows_of(&[PARKED_UNHELD]));
        }
    }
}

/// The planned handoff with the outgoing host's registration ended at the commit: `handed` with the parked status
/// where `publishes`, under a restart grace of `grace` rounds where one is named.
fn handed_parked((grace, observe): (Option<u64>, u64), root: u64, publishes: bool) -> Row {
    let case = Case {
        handed: Some(Some(0)),
        grace,
        publishes,
        observe,
        ..Case::default()
    };
    armed(&Config::planned_handoff(root), case)
}

/// A boot of the outgoing host at the transfer's commit parks the target on `Unheld`. The run's one page is the
/// gate's halt, `wave-halted`, which waits for the gate's progress bound and first fires 574 or 575 rounds behind
/// the commit, beside the tickets `producer-missing` and `shard-silent`. Under the parked status `hold-no-holder`
/// fires 10 or 11 rounds behind the commit, and the gate reads the target's refused restart and halts 12 or 13
/// rounds behind it.
#[test]
fn a_target_parked_on_an_unheld_reservation_pages_at_the_gate_s_progress_bound_alone() {
    use crate::failover::rollout::State;
    let silent_rows = [
        ("producer-missing", TICKET),
        ("shard-silent", TICKET),
        ("wave-halted", PAGE),
    ];
    let published_rows = [
        ("hold-no-holder", PAGE),
        ("shard-silent", TICKET),
        ("wave-halted", PAGE),
    ];
    for root in ROOTS {
        let silent = handed_parked((None, 600), root, false);
        let read = pages(&silent, &[HANDED_AT], 1006);
        fired_as(
            &read,
            &silent_rows,
            &[("wave-halted", &[574, 575])],
            "silent",
        );
        assert_eq!(read.checked, 0);
        assert_eq!(
            gate_end(&silent.report),
            (State::Halted, Some("ProgressUnverified"))
        );

        let published = handed_parked((None, 600), root, true);
        let read = pages(&published, &[HANDED_AT], 1006);
        let timed: [(&str, &[i64]); 2] =
            [("hold-no-holder", &[10, 11]), ("wave-halted", &[12, 13])];
        fired_as(&read, &published_rows, &timed, "published");
        assert!(read.entries.contains(PARKED_UNHELD), "{:?}", read.entries);
        assert_eq!(
            gate_end(&published.report),
            (State::Halted, Some("RestartRefused"))
        );
        for row in [&silent, &published] {
            assert_eq!(row.case.not_live[HANDED_AT], 600);
            assert_eq!(takeovers(&row.report), []);
        }
    }
}

/// The same boot under a restart grace of 100 rounds. The loop names the outgoing host H0 standby of the handed
/// shard again, so the parked target's silence drops its host's health bit past the grace: H0 and the target take
/// the shard over in turn, five takeovers that each write the record and refuse `Holder`, and H0's own health bit
/// drops while its refused restart is silent, so H3 takes over H0's two serving shards. Under the parked status no
/// takeover starts and no record moves.
#[test]
fn past_the_restart_grace_a_silent_target_costs_the_outgoing_host_its_two_serving_shards() {
    let refused = |host| (S3, host, Some("Holder"), ONE_REPORT);
    for root in ROOTS {
        let silent = handed_parked((Some(100), 600), root, false);
        let taken = takeovers(&silent.report);
        let of_handed: Vec<_> = taken
            .iter()
            .filter(|taken| taken.0 == S3)
            .copied()
            .collect();
        let turns = [
            refused(1001),
            refused(1006),
            refused(1001),
            refused(1006),
            refused(1001),
        ];
        assert_eq!(of_handed, turns);
        let others: Vec<_> = taken
            .iter()
            .filter(|taken| taken.0 != S3)
            .copied()
            .collect();
        assert_eq!(others, [(1, 1004, None, DONE), (2, 1004, None, DONE)]);
        assert_eq!(moves(&silent.case), [1, 1, 5, 0, 0, 0]);
        assert_eq!(silent.case.not_live[HANDED_AT], 600);
        assert_eq!(pages(&silent, &[HANDED_AT], 1006).checked, 0);

        let published = handed_parked((Some(100), 600), root, true);
        assert_eq!(takeovers(&published.report), []);
        assert_eq!(moves(&published.case), [0; 6]);
        assert_eq!(published.case.not_live, [0, 0, 600, 0, 0, 0]);
        let read = pages(&published, &[HANDED_AT], 1006);
        assert_eq!(read.fired["hold-no-holder"].0, PAGE);
    }
}

/// Every host of zone 1 stops and returns with its registrations ended, and its six restarts park on `Unheld`. The
/// run's five rows are tickets. Under the parked status the page `hold-no-holder` fires on each of the six volumes,
/// first 60 rounds behind the stop, and `producer-missing` fires in no row.
#[test]
fn a_returned_zone_s_parked_restarts_raise_tickets_and_the_parked_status_raises_six_pages() {
    let tickets = [
        ("fresh-held-zone-host", TICKET),
        ("host-silent", TICKET),
        ("need-fresh", TICKET),
        ("producer-missing", TICKET),
        ("shard-silent", TICKET),
    ];
    let paged = [
        ("fresh-held-zone-host", TICKET),
        ("hold-no-holder", PAGE),
        ("host-silent", TICKET),
        ("need-fresh", TICKET),
        ("shard-silent", TICKET),
    ];
    for root in ROOTS {
        for (publishes, rows) in [(false, tickets), (true, paged)] {
            let case = Case {
                boot: Some(Boot::Crash),
                publishes,
                observe: OBSERVE,
                ..Case::default()
            };
            let row = armed(&Config::zone_loss(root), case);
            let read = pages(&row, &[0, 1, 2], 1001);
            fired_as(&read, &rows, &[], "zone return");
            assert_eq!(row.case.not_live, [400, 400, 400, 400, 400, 400, 0, 0]);
            let checked = if publishes { read.reports } else { 0 };
            assert_eq!(read.checked, checked);
            if publishes {
                assert_eq!(read.fired["hold-no-holder"].1, 60);
                let volumes: BTreeSet<String> = alarm_series(&row, "hold-no-holder");
                assert_eq!(volumes.len(), 6, "{volumes:?}");
            }
        }
    }
}

/// The series `row` fired on over the run's sealed records.
fn alarm_series(row: &Row, id: &str) -> BTreeSet<String> {
    let catalog = crate::failover::report::alarm_tests::catalog();
    let (inputs, _) = alarms::inputs(&row.report.alarm_log);
    (alarms::fired(&catalog, &inputs).into_iter())
        .filter(|fired| fired.row == id)
        .map(|fired| fired.series)
        .collect()
}

/// A serving owner's registration ends while its process, its attachment and its device stand, as a reset of the
/// controller ends a registrant. The tenure withdraws at its next poll with no flip request and stays withdrawn:
/// the shard has no live endpoint for 399 of the 400 rounds read and no takeover starts. Its entry stands in each
/// report, so the zone's status counts the shard blocked and the one row is the ticket `shard-blocked`, 14 rounds
/// behind the event. The entry carries no recovery check, so `hold-no-holder` reads nothing, and the parked status
/// changes no row here.
#[test]
fn a_serving_owner_whose_registration_ends_withdraws_and_raises_the_ticket_of_a_blocked_shard() {
    for root in ROOTS {
        for form in FORMS {
            for publishes in [false, true] {
                let case = Case {
                    live: true,
                    publishes,
                    ..case_of(Some(form), Some((3, 20)))
                };
                let row = armed(&Config::settle(root), case);
                let name = format!("{form:?}, published {publishes}");
                assert_eq!(row.case.removed, [(3, true)], "{name}");
                assert_eq!(row.case.not_live, [0, 0, 0, 399, 0, 0], "{name}");
                assert_eq!(takeovers(&row.report), [], "{name}");
                assert!(row.case.flips.iter().all(|&flips| flips == 0), "{name}");
                let read = pages(&row, &[3], 1004);
                fired_as(
                    &read,
                    &[("shard-blocked", TICKET)],
                    &[("shard-blocked", &[14])],
                    &name,
                );
                assert_eq!(read.checked, 0, "{name}");
                let withdrawn = read
                    .entries
                    .iter()
                    .filter(|entry| entry.starts_with("withdrawn/"));
                assert_eq!(
                    withdrawn.collect::<Vec<_>>(),
                    ["withdrawn/unheld/false/-"],
                    "{name}"
                );
            }
        }
    }
}
