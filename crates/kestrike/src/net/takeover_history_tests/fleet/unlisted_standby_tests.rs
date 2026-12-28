use super::ended::Case;
use super::ended_tests::armed;
use super::*;

const OBSERVE: u64 = 400;
const ROOTS: std::ops::RangeInclusive<u64> = 1..=8;
const LEADS: [u64; 5] = [0, 8, 20, 40, 80];
const PLACED: [(usize, usize); 3] = [(0, 3), (1, 3), (2, 5)];
const SETTLED: [usize; 6] = [1, 1, 1, 0, 0, 0];

fn dropped(cell: usize, member: usize, lead: u64) -> Case {
    Case {
        unlisted: Some((cell, member, lead)),
        observe: OBSERVE,
        ..Case::default()
    }
}

fn unfenced_refusals(row: &super::ended_tests::Row, cell: usize) -> usize {
    use crate::failover::report::{
        Reader, RecordedRole, RecoveryCheck, RecoveryKind, RecoveryOutcome, ReportKey,
    };
    let (case, report) = (&row.case, &row.report);
    let shard = &report.shards[cell];
    let (standby, placed) = (shard.standby, shard.placement.shard);
    let volume = case.volumes[cell];
    let from_us = case.event.expect("the owner's crash") * ROUND_US;
    let key = |host: Host| Some(ReportKey::derive(&hosts::host_key(host)));
    let mut reader = Reader::default();
    let mut refusals = 0;
    let reports =
        (report.alarm_log.sealed.iter()).filter(|sealed| sealed.source == alarms::Source::Report);
    for sealed in reports {
        let Ok(read) = reader.accept(&sealed.bytes, key) else {
            continue;
        };
        let refused = read.entries.iter().any(|entry| {
            (entry.shard, entry.volume, entry.role) == (placed, volume, Some(RecordedRole::Standby))
                && entry.recovery.kind == Some(RecoveryKind::Takeover)
                && entry.recovery.outcome == Some(RecoveryOutcome::Refused)
                && entry.recovery.check == Some(RecoveryCheck::Unfenced)
        });
        let behind = sealed.at_us >= from_us;
        refusals += usize::from(read.writer.host == standby && behind && refused);
    }
    refusals
}

pub(super) fn owner_changes(case: &Case) -> Vec<usize> {
    let changes = |cell: usize| {
        let seen = case.owners.iter().filter(|seen| seen.0 == cell);
        let hosts: Vec<u64> = seen.map(|seen| seen.1).collect();
        hosts.windows(2).filter(|pair| pair[0] != pair[1]).count()
    };
    (0..case.not_live.len()).map(changes).collect()
}

#[test]
fn a_standby_attachment_dropped_ahead_of_the_owner_s_crash_is_requested_again_and_its_shard_settles()
 {
    for root in ROOTS {
        for lead in LEADS {
            for (cell, member) in PLACED {
                let name = format!("root {root} lead {lead} cell {cell}");
                let row = armed(&Config::reenroll(root), dropped(cell, member, lead));
                let (case, report) = (&row.case, &row.report);
                assert_eq!(owner_changes(case), SETTLED, "{name}: {:?}", case.trace);
                assert_eq!(case.refused, 0, "{name}");
                assert!(
                    case.requested >= 1 && !case.gone,
                    "{name}: {}",
                    case.requested
                );
                assert!(case.flips.iter().all(|&flips| flips == 0), "{name}");
                let others = (0..3).filter(|other| *other != cell);
                let beside = others.map(|other| case.not_live[other]).max().unwrap();
                assert!(
                    case.not_live[cell] <= beside + 3,
                    "{name}: {:?}",
                    case.not_live
                );
                assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{name}");
                assert_eq!(
                    report.credit(),
                    Verdict::Pass,
                    "{name}: {}",
                    report.summary()
                );
            }
        }
    }
}

#[test]
fn an_attach_request_that_never_lands_leaves_the_shard_behind_its_fence_and_moves_no_other_shard() {
    for root in ROOTS {
        for sync in [None, Some(3)] {
            let name = format!("root {root} sync {sync:?}");
            let case = Case {
                unlanded: true,
                sync,
                ..dropped(0, 3, 40)
            };
            let row = armed(&Config::reenroll(root), case);
            let (case, report) = (&row.case, &row.report);
            assert_eq!(owner_changes(case), [0, 1, 1, 0, 0, 0], "{name}");
            assert_eq!(case.not_live[0], OBSERVE as u32, "{name}");
            assert_eq!(case.not_live[3..], [0, 0, 0], "{name}");
            assert_eq!(case.refused, 0, "{name}");
            assert!(
                case.requested >= 2 && case.gone,
                "{name}: {}",
                case.requested
            );
            assert!(case.flips.iter().all(|&flips| flips == 0), "{name}");
            assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{name}");
            assert_eq!(report.credit().rule(), Some(oracles::UNSETTLED), "{name}");
            let failed: Vec<&str> = report.failures().filter_map(Verdict::rule).collect();
            assert_eq!(failed, [oracles::UNSETTLED], "{name}: {}", report.summary());
            let dropped = report.shards[0].placement.shard.get();
            assert!(
                case.nominated.iter().any(|&(_, shard)| shard == dropped),
                "{name}: a nomination of the dropped shard: {:?}",
                case.nominated
            );
            assert!(
                unfenced_refusals(&row, 0) > 0,
                "{name}: the standby reports its takeover refused `Unfenced` behind the owner's crash"
            );
        }
    }
}

#[test]
fn with_both_attachments_gone_and_a_request_that_never_lands_the_standby_writes_no_takeover() {
    for root in ROOTS {
        let name = format!("root {root}");
        let case = Case {
            unlanded: true,
            owner_gone: true,
            ..dropped(0, 3, 40)
        };
        let row = armed(&Config::reenroll(root), case);
        let (case, report) = (&row.case, &row.report);
        assert_eq!(
            owner_changes(case),
            [0, 1, 1, 0, 0, 0],
            "{name}: {:?}",
            case.trace
        );
        assert_eq!(
            case.refused, 0,
            "{name}: no driver start follows a takeover write"
        );
        assert_eq!(case.not_live[0], OBSERVE as u32, "{name}");
        assert!(
            case.requested >= 2 && case.gone,
            "{name}: {}",
            case.requested
        );
        assert!(unfenced_refusals(&row, 0) > 0, "{name}");
        let listed = &report.evidence.listed[0].1;
        assert!(listed.is_empty(), "{name}: {listed:?}");
        assert_eq!(report.verdicts.one_owner, Verdict::Pass, "{name}");
    }
}
