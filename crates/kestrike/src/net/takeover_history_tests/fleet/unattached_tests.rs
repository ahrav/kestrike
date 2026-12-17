use std::collections::BTreeMap;

use super::unattached::{CASE, Case, Seen};
use super::*;

pub(super) const OBSERVE: u64 = 400;
pub(super) const WARM: [u64; 3] = [20, 40, 80];
pub(super) const ROOTS: std::ops::RangeInclusive<u64> = 1..=8;
pub(super) const ORDER: &str =
    "an attach request preceded its attach record or a detach preceded its pair's drop";
const UNSCRIPTED: &str = "a tenure's serving duties ended at an exit its scenario does not script";
pub(super) const SETTLED: [usize; 6] = [1, 1, 1, 0, 0, 0];
const MOVED: [usize; 6] = [2, 2, 1, 1, 0, 0];

pub(super) struct Row {
    pub(super) case: Case,
    pub(super) report: Report,
}

pub(super) fn armed(root: u64, case: Case) -> Row {
    CASE.with(|armed| *armed.borrow_mut() = Some(case));
    let report = run(&Config::reenroll(root));
    let case = CASE.with(|armed| armed.borrow_mut().take());
    let case = case.expect("the armed case");
    let report = report.unwrap_or_else(|stopped| panic!("{stopped:?}: {:?}", case.trace));
    Row { case, report }
}

pub(super) fn case_of(cell: usize, member: usize, drops: bool, lead: u64) -> Case {
    Case {
        cell,
        member,
        drops,
        lead,
        observe: OBSERVE,
        ..Case::default()
    }
}

fn fired(report: &Report) -> BTreeMap<String, u32> {
    let catalog = crate::failover::report::alarm_tests::catalog();
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "a sealed record the production readers refuse");
    let mut counts = BTreeMap::new();
    for firing in alarms::fired(&catalog, &inputs) {
        *counts.entry(firing.row).or_insert(0) += 1;
    }
    counts
}

fn from_loss(case: &Case, seen: &Seen) -> Vec<(usize, u64, u32, u64)> {
    let lost = case.lost.expect("the owner host's crash");
    (seen.iter())
        .map(|&(cell, host, tries, round)| (cell, host, tries, round - lost))
        .collect()
}

/// The record's owners of each cell behind the loss, less the one the loss found.
pub(super) fn moves(case: &Case) -> Vec<usize> {
    let owners = |cell: usize| case.owners.iter().filter(|seen| seen.0 == cell).count();
    (0..case.not_live.len())
        .map(|cell| owners(cell) - 1)
        .collect()
}

pub(super) fn shown(name: &str, root: u64, row: &Row) -> String {
    let (case, report) = (&row.case, &row.report);
    let refused: Vec<(u32, u64, &str)> = (report.hosts.takeovers.iter())
        .filter_map(|attempt| Some((attempt.shard, attempt.host, attempt.refused.as_deref()?)))
        .collect();
    let owners = from_loss(case, &case.owners);
    let behind: Vec<_> = owners.iter().filter(|seen| seen.3 > 0).collect();
    format!(
        "row {name}: root {root} cell {} member {} drops {} lead {} cut {:?} relist {:?} relisted {:?}: order breaks {}, \
         refused connects {}, refused takeovers {refused:?}, owners behind the loss {behind:?}, endpoints live {:?} (cell, host, E, rounds \
         from the loss), owner changes {:?}, rounds with no live endpoint {:?}, flip requests {:?}, closed with a \
         request {:?}, torn {}, alarms {:?}, volume kept {:?}, credit {:?}",
        case.cell,
        case.member,
        case.drops,
        case.lead,
        case.cut,
        case.relist,
        (
            case.relisted.zip(case.lost).map(|(at, lost)| at - lost),
            &case.rerun
        ),
        case.breaks.len(),
        case.refused,
        from_loss(case, &case.lives),
        moves(case),
        case.not_live,
        case.flips,
        case.retired,
        report.duties.torn.len(),
        fired(report).keys().collect::<Vec<_>>(),
        report.verdicts.keeps_volume.rule(),
        report.credit().rule(),
    )
}

/// The control of `row`: the same root and lead with the attachment listed.
fn control(name: &str, root: u64, row: &Row) {
    let case = &row.case;
    let kept = armed(root, case_of(case.cell, case.member, false, case.lead));
    println!("{}", shown(name, root, &kept));
    let (case, report) = (&kept.case, &kept.report);
    assert_eq!((case.breaks.len(), case.refused), (0, 0));
    assert_eq!(moves(case), SETTLED);
    assert_eq!(case.not_live, [21, 21, 21, 0, 0, 0]);
    assert!(case.flips.iter().all(|&flips| flips == 0) && case.retired.is_empty());
    assert!(report.duties.torn.is_empty() && !fired(report).contains_key("hold-device"));
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
}

fn dropped(name: &str, root: u64, cell: usize, member: usize, lead: u64) -> Row {
    let row = armed(root, case_of(cell, member, true, lead));
    println!("{}", shown(name, root, &row));
    control(name, root, &row);
    let (case, report) = (&row.case, &row.report);
    assert_eq!(
        (case.breaks.len(), case.refused),
        (1, 2),
        "{:?}",
        case.trace
    );
    assert_eq!(report.recon.breaks, case.breaks);
    let host = report.shards[cell].standby.get();
    let shard = cell as u32 + 1;
    let refused: Vec<_> = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.refused.is_some())
        .collect();
    let [attempt] = refused[..] else {
        panic!("{refused:?}");
    };
    assert_eq!((attempt.shard, attempt.host), (shard, host));
    assert_eq!(attempt.refused.as_deref(), Some("Ready"));
    assert!(attempt.commands.is_empty(), "{attempt:?}");
    assert!(fired(report).contains_key("hold-device"));
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
    row
}

#[test]
fn a_lone_standby_with_no_attachment_takes_the_record_and_another_host_serves_14_rounds_later() {
    for root in ROOTS {
        for lead in WARM {
            let row = dropped("lone", root, 2, 5, lead);
            let (case, report) = (&row.case, &row.report);
            assert_eq!(moves(case), [1, 1, 2, 0, 0, 0]);
            assert_eq!(case.not_live, [21, 21, 35, 0, 0, 0]);
            assert!(case.flips.iter().all(|&flips| flips == 0) && case.retired.is_empty());
            assert!(report.duties.torn.is_empty());
            assert_eq!(report.verdicts.keeps_volume, Verdict::Pass);
            assert_eq!(report.verdicts.retained, Verdict::Pass);
            assert_eq!(report.credit().rule(), Some(ORDER));
        }
    }
}

#[test]
fn a_standby_host_with_other_shards_loses_each_of_them_behind_its_held_takeover() {
    for root in ROOTS {
        for lead in WARM {
            for cell in [0, 1] {
                let row = dropped("shared", root, cell, 3, lead);
                let (case, report) = (&row.case, &row.report);
                assert_eq!(moves(case), MOVED);
                assert_eq!(case.not_live, [34, 35, 21, 16, 0, 0]);
                // The request is the bring-up's of the tenure the host took beside the held shard.
                let mut flips = [0; 6];
                flips[1 - cell] = 1;
                assert_eq!(case.flips, flips);
                let [closed] = &case.retired[..] else {
                    panic!("{:?}", case.retired);
                };
                assert!(
                    closed.contains("ReportTrigger(ForeignHolder)")
                        && closed.contains("Short(Retire(")
                );
                assert_eq!(report.duties.torn.len(), 2);
                assert_eq!(
                    report.verdicts.keeps_volume.rule(),
                    Some(oracles::FLIP_REQUEST)
                );
                assert_eq!(report.credit().rule(), Some(oracles::FLIP_REQUEST));
            }
        }
    }
}

#[test]
fn inside_the_loop_s_warm_up_the_shard_waits_104_rounds_for_a_live_endpoint() {
    for root in ROOTS {
        let lone = dropped("warm-up", root, 2, 5, 0);
        assert_eq!(moves(&lone.case), [1, 1, 2, 0, 0, 0]);
        assert_eq!(lone.case.not_live, [21, 21, 104, 0, 0, 0]);
        assert_eq!(lone.report.credit().rule(), Some(ORDER));
        let shared = dropped("warm-up", root, 0, 3, 0);
        assert_eq!(moves(&shared.case), MOVED);
        assert_eq!(shared.case.not_live, [104, 39, 21, 16, 0, 0]);
        assert!(shared.case.retired.is_empty());
        assert_eq!(shared.report.credit().rule(), Some(ORDER));
    }
}

#[test]
fn a_host_cut_off_before_its_new_tenures_first_polls_ends_them_with_flip_requests() {
    for root in ROOTS {
        for after in [6, 8, 10, 12, 14, 16, 18, 20, 24] {
            let case = Case {
                cut: Some((3, after)),
                ..case_of(0, 3, false, 40)
            };
            let row = armed(root, case);
            println!("{}", shown("cut", root, &row));
            let (case, report) = (&row.case, &row.report);
            assert_eq!((case.breaks.len(), case.refused), (0, 0));
            assert_eq!(moves(case), MOVED);
            if after >= 18 {
                assert!(case.flips.iter().all(|&flips| flips == 0) && case.retired.is_empty());
                assert_eq!(report.verdicts.keeps_volume, Verdict::Pass);
                assert!(report.failures().next().is_none(), "{}", report.summary());
                continue;
            }
            assert_eq!(case.flips, [1, 1, 0, 0, 0, 0]);
            assert_eq!(case.retired.len(), 2);
            let risen = if after == 16 {
                "Some(Live)"
            } else {
                "Short(Retire("
            };
            for closed in &case.retired {
                assert!(closed.contains("ReportTrigger(ForeignHolder)") && closed.contains(risen));
            }
            assert_eq!(
                report.verdicts.keeps_volume.rule(),
                Some(oracles::FLIP_REQUEST)
            );
            let rule = if after == 16 {
                UNSCRIPTED
            } else {
                oracles::FLIP_REQUEST
            };
            assert_eq!(report.credit().rule(), Some(rule));
        }
    }
}

#[test]
fn with_no_case_armed_the_loss_keeps_its_credit() {
    let report = run(&Config::reenroll(1)).expect("a run that ends");
    assert_eq!(report.credit(), Verdict::Pass, "{}", report.summary());
    assert_eq!(report.alarms(), Verdict::Pass, "{}", report.summary());
}

/// The view period of the serving duties, in rounds: the period the sync arms give each host's agent.
pub(super) const VIEW: u64 = 3;

/// A dropped row of `cell` and `member` at lead 40 with the hosts' agents synced each view period.
pub(super) fn synced(cell: usize, member: usize) -> Case {
    Case {
        sync: Some(VIEW),
        ..case_of(cell, member, true, 40)
    }
}

/// The checks every dropped row of the edge arms shares: the made detach's one order break and no flip request.
pub(super) fn quiet(row: &Row, connects: u32) {
    let (case, report) = (&row.case, &row.report);
    assert_eq!(
        (case.breaks.len(), case.refused),
        (1, connects),
        "{:?}",
        case.trace
    );
    assert!(case.flips.iter().all(|&flips| flips == 0) && case.retired.is_empty());
    assert_eq!(report.verdicts.one_owner, Verdict::Pass);
    assert_eq!(report.verdicts.keeps_volume, Verdict::Pass);
    assert_eq!(report.credit().rule(), Some(ORDER));
}

#[test]
fn a_listing_that_shows_the_attachment_again_starts_no_incarnation_of_the_held_process() {
    for root in ROOTS {
        for after in [6, 12, 24, 80] {
            let lone = Case {
                relist: Some(after),
                ..case_of(2, 5, true, 40)
            };
            let lone = armed(root, lone);
            println!("{}", shown("relisted", root, &lone));
            assert_eq!(lone.case.relisted, lone.case.lost.map(|lost| lost + after));
            assert_eq!(lone.case.refused, 2);
            assert_eq!(moves(&lone.case), [1, 1, 2, 0, 0, 0]);
            assert_eq!(lone.case.not_live, [21, 21, 35, 0, 0, 0]);
            let shared = Case {
                relist: Some(after),
                ..case_of(0, 3, true, 40)
            };
            let shared = armed(root, shared);
            println!("{}", shown("relisted", root, &shared));
            assert_eq!(shared.case.refused, 2);
            assert_eq!(moves(&shared.case), MOVED);
            assert_eq!(shared.case.not_live, [34, 35, 21, 16, 0, 0]);
        }
    }
}

#[test]
fn a_held_standby_whose_attachment_returns_ahead_of_the_second_takeover_serves_the_shard_itself() {
    for root in ROOTS {
        for (cell, member) in [(2, 5), (0, 3)] {
            // Ahead of the takeover's connect, 5 rounds behind the loss, the takeover meets its device.
            for after in [0, 2, 4] {
                let case = Case {
                    relist: Some(after),
                    reruns: true,
                    ..synced(cell, member)
                };
                let row = armed(root, case);
                println!("{}", shown("returned", root, &row));
                quiet(&row, 0);
                assert!(row.case.rerun.is_empty());
                assert_eq!(moves(&row.case), SETTLED);
                assert_eq!(row.case.not_live, [21, 21, 21, 0, 0, 0]);
            }
            // Behind the refused connect and ahead of the second host's takeover, the held host's restart takes
            // the shard at its next attempt one round behind the return, and no other shard moves.
            for after in [6_u64, 8, 10, 12, 14, 16] {
                let case = Case {
                    relist: Some(after),
                    reruns: true,
                    ..synced(cell, member)
                };
                let row = armed(root, case);
                println!("{}", shown("returned", root, &row));
                quiet(&row, 2);
                assert_eq!(row.case.rerun, [member]);
                let host = row.report.shards[cell].standby.get();
                let owners = from_loss(&row.case, &row.case.owners);
                let mut own = owners.iter().filter(|seen| seen.0 == cell && seen.3 > 0);
                assert_eq!(own.next(), Some(&(cell, host, 6, 5)));
                assert_eq!(own.next(), Some(&(cell, host, 7, after + 1)));
                assert_eq!(own.next(), None);
                let mut changes = SETTLED;
                changes[cell] = 2;
                assert_eq!(moves(&row.case), changes);
                let mut dark = [21, 21, 21, 0, 0, 0];
                dark[cell] = 17 + after as u32;
                assert_eq!(row.case.not_live, dark);
            }
        }
        // Behind the second host's takeover the return changes no owner: the rows read as with no return.
        for after in [18, 24, 80] {
            let lone = Case {
                relist: Some(after),
                reruns: true,
                ..synced(2, 5)
            };
            let lone = armed(root, lone);
            println!("{}", shown("returned", root, &lone));
            quiet(&lone, 2);
            assert_eq!(moves(&lone.case), [1, 1, 2, 0, 0, 0]);
            assert_eq!(lone.case.not_live, [21, 21, 35, 0, 0, 0]);
            let shared = Case {
                relist: Some(after),
                reruns: true,
                ..synced(0, 3)
            };
            let shared = armed(root, shared);
            println!("{}", shown("returned", root, &shared));
            assert_eq!(shared.case.refused, 2);
            assert_eq!(moves(&shared.case), [2, 2, 1, 0, 0, 0]);
            assert_eq!(shared.case.not_live, [34, 35, 21, 0, 0, 0]);
            assert_eq!(shared.case.flips, [0, 1, 0, 0, 0, 0]);
        }
    }
}

#[test]
fn the_held_host_keeps_the_shard_it_owned_since_boot_where_its_agent_syncs_inside_36_rounds() {
    for root in ROOTS {
        for lead in WARM {
            for cell in [0, 1] {
                // A period of 48 syncs 28 rounds behind the loss at a lead of 20, which is inside the window, and
                // outside it at the other leads: 8 and 56 rounds behind at 40, 16 and 64 rounds behind at 80.
                let wide = Some(48);
                let periods = [Some(1), Some(VIEW), Some(12), Some(36), wide, None];
                for sync in periods {
                    let case = Case {
                        sync,
                        ..case_of(cell, 3, true, lead)
                    };
                    let row = armed(root, case);
                    println!("{}", shown("synced", root, &row));
                    let (case, report) = (&row.case, &row.report);
                    assert_eq!((case.breaks.len(), case.refused), (1, 2));
                    // The shard the host took beside the held one moves in every row, with its flip request.
                    let mut flips = [0; 6];
                    flips[1 - cell] = 1;
                    assert_eq!(case.flips, flips);
                    assert_eq!(report.credit().rule(), Some(oracles::FLIP_REQUEST));
                    // The shard the host owned since boot moves only where no sync falls between the second
                    // host's takeover, 18 rounds behind the loss, and its own, 56 rounds behind; a sync 52 rounds
                    // behind the loss still keeps it.
                    let late = sync.is_none() || (sync == wide && lead != 20);
                    let (changes, dark, torn) = match late {
                        true => (MOVED, [34, 35, 21, 16, 0, 0], 2),
                        false => ([2, 2, 1, 0, 0, 0], [34, 35, 21, 0, 0, 0], 1),
                    };
                    assert_eq!(moves(case), changes, "sync {sync:?}");
                    assert_eq!(case.not_live, dark, "sync {sync:?}");
                    assert_eq!(report.duties.torn.len(), torn, "sync {sync:?}");
                }
            }
        }
    }
}

#[test]
fn with_every_zone_loop_down_at_the_loss_the_shard_of_an_unattached_standby_waits_for_the_loop() {
    for root in ROOTS {
        for (cell, member) in [(2, 5), (0, 3)] {
            // The second host takes the lone standby's shard a round later than the shared host's.
            let later = u32::from(cell == 2);
            let waits = [
                (50, 104),
                (100, 148 + later),
                (200, 248 + later),
                (600, OBSERVE as u32),
            ];
            for (rounds, dark) in waits {
                let down = Some((0, rounds));
                // The control: the listed standby's takeover needs no zone loop.
                let kept = Case {
                    loop_down: down,
                    sync: Some(VIEW),
                    ..case_of(cell, member, false, 40)
                };
                let kept = armed(root, kept);
                println!("{}", shown("loop-down", root, &kept));
                assert_eq!((kept.case.breaks.len(), kept.case.refused), (0, 0));
                assert_eq!(moves(&kept.case), SETTLED);
                assert_eq!(kept.case.not_live, [21, 21, 21, 0, 0, 0]);
                assert_eq!(kept.report.credit(), Verdict::Pass);
                let row = Case {
                    loop_down: down,
                    ..synced(cell, member)
                };
                let row = armed(root, row);
                println!("{}", shown("loop-down", root, &row));
                quiet(&row, 2);
                assert_eq!(row.case.not_live[cell], dark);
                // Past the horizon no host takes the shard: its record names the held host to the last round.
                let changes = moves(&row.case)[cell];
                assert_eq!(changes, if rounds > OBSERVE { 1 } else { 2 });
            }
            // The attachment's return ends the wait with no zone loop.
            let back = Case {
                loop_down: Some((0, 600)),
                relist: Some(100),
                reruns: true,
                ..synced(cell, member)
            };
            let back = armed(root, back);
            println!("{}", shown("loop-down-returned", root, &back));
            quiet(&back, 2);
            assert_eq!(back.case.not_live[cell], 117);
        }
    }
}
