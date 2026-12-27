use super::lost::{Case, SINGLE};
use super::tests::passing;
use super::*;
use crate::failover::loss::Phase;
use crate::failover::records::{Reach, VolumeState};
use crate::failover::zone_loop::status::Blocker;

const SHARD: &str = "shard 6";

fn unproved(case: Case) -> Report {
    let config = Config::single_loss(1, case).hostile(Plant::UnprovedMove, SINGLE as u32);
    let report = run(&config).expect("a run that ends");
    assert!(report.planted, "{case:?}");
    let (_, history) = &report.evidence.histories[SINGLE];
    let generations = history.iter().map(|record| record.generation.get());
    assert_eq!(generations.max(), Some(4), "{case:?}");
    report
}

#[test]
fn control_a_single_host_shard_that_moves_with_no_lost_disk_fails_by_its_generation_and_by_its_receipt()
 {
    let cases = [
        (Case::Kept, oracles::GENERATION),
        (Case::Stopped, oracles::HOST_LOSS),
        (Case::CutOff, oracles::HOST_LOSS),
    ];
    for (case, rule) in cases {
        let report = unproved(case);
        let moved = Verdict::Fail(rule, SHARD.to_owned());
        assert_eq!(report.verdicts.keeps_volume, moved, "{case:?}");
        let evidence = &report.evidence;
        let written = Volumes {
            flips: 0,
            ..evidence.volumes
        };
        let seeded: Vec<_> = (evidence.histories.iter())
            .map(|(shard, history)| (*shard, history[..1].to_vec()))
            .collect();
        let judged = oracles::keeps_volume(&seeded, written, 1, &evidence.losses);
        let provisioned = "1 volume writes, 1 receipts".to_owned();
        assert_eq!(
            judged,
            Verdict::Fail(oracles::PROVISIONED, provisioned),
            "{case:?}"
        );
    }
}

#[test]
fn a_single_host_shard_moves_behind_its_ended_instance_and_no_other_shard_s_count_is_excused() {
    for case in [Case::Ended, Case::StoppedThenEnded] {
        let report = unproved(case);
        assert_eq!(report.verdicts.keeps_volume, Verdict::Pass, "{case:?}");
        assert_eq!(report.evidence.volumes, Volumes::default(), "{case:?}");
        assert_eq!(report.volumes.lost[0], 6, "{case:?}");
        assert_eq!(report.evidence.replaced[0], (1, 1), "{case:?}");
        let served = report.shards[SINGLE].recoveries.last().expect("a recovery");
        assert_eq!(
            (served.tenure, served.host.get()),
            (Tenure { g: 4, a: 2 }, 1006),
            "{case:?}"
        );
    }
}

fn parks_of(report: &Report) -> Vec<(u64, MetadataOutcome)> {
    let parks = super::lost::device_parks(report);
    parks
        .map(|(_, tenure, outcome)| (tenure.g, outcome))
        .collect()
}

#[test]
fn a_swapped_disk_is_refused_in_each_slot_and_the_recorded_disk_serves_on_at_the_new_generation() {
    let report = unproved(Case::OldDisk);
    let refused = [
        (3, MetadataOutcome::BlankDevice),
        (4, MetadataOutcome::OtherDevice),
    ];
    assert_eq!(parks_of(&report), refused);
    let served = report.shards[SINGLE].recoveries.iter();
    let served: Vec<Tenure> = served.map(|recovered| recovered.tenure).collect();
    let tenure = |g, a| Tenure { g, a };
    assert_eq!(served, [tenure(3, 10), tenure(4, 2), tenure(4, 6)]);
    assert_eq!(report.verdicts.retained, Verdict::Pass);
    assert_eq!(report.hosts.stale_hits, 0);
    assert!(report.shards[SINGLE].invalidated.contains(&lost::COVERED));
}

#[test]
fn a_listed_disk_with_a_valid_root_of_another_format_is_refused_with_no_device_write() {
    let report = unproved(Case::ForeignRoot);
    assert_eq!(parks_of(&report), [(4, MetadataOutcome::OtherDevice)]);
    assert_eq!(report.shards[SINGLE].recoveries.len(), 1);
}

const HISTORY: std::ops::RangeInclusive<u64> = 1..=3;

fn versions(report: &Report) -> &[ShardRecord] {
    &report.evidence.histories[SINGLE].1
}

fn generations(report: &Report) -> Vec<u64> {
    let mut seen: Vec<u64> = versions(report)
        .iter()
        .map(|r| r.generation.get())
        .collect();
    seen.dedup();
    seen
}

fn state_of(report: &Report, volume: crate::failover::records::VolumeId) -> Option<VolumeState> {
    let mut histories = report.evidence.volume_histories.iter();
    let (_, records) = histories.find(|(of, _)| *of == volume)?;
    records.last().map(|(_, record)| record.state)
}

fn assert_moved_once(report: &Report, named: &str) {
    assert_eq!(generations(report), [3, 4], "{named}");
    let displaced = versions(report)[0].active;
    assert_eq!(
        state_of(report, displaced),
        Some(VolumeState::Retired),
        "{named}"
    );
    let neighbour = report.shards[SINGLE].neighbour;
    assert_eq!((neighbour.offered, neighbour.served), (5, 5), "{named}");
    assert_eq!(report.hosts.stale_hits, 0, "{named}");
    assert!(
        report.shards[SINGLE].invalidated.contains(&lost::COVERED),
        "{named}"
    );
}

fn history(case: Case, judge: impl Fn(&Report, &str)) {
    for root in HISTORY {
        let config = Config::single_loss(root, case);
        let report = passing(&config);
        judge(&report, &format!("{case:?} root {root}"));
        assert_eq!(replay(&config, &report.recording()), Ok(report));
    }
}

#[test]
fn an_ended_instance_moves_its_shard_once_and_the_shard_fills_again_beside_a_shared_replacement() {
    history(Case::Ended, |report, named| {
        assert_moved_once(report, named);
        let moved: Vec<_> = lost::moves(report)
            .iter()
            .map(|m| (m.shard, m.reach))
            .collect();
        assert_eq!(moved, [(6, Reach::Instance), (5, Reach::Shared)], "{named}");
        let line = lost::line(report);
        assert!(
            line.contains("shard 6 Instance answered"),
            "{named}: {line}"
        );
        assert!(line.contains("shard 5 Shared answered"), "{named}: {line}");
    });
    history(Case::EndedAttached, assert_moved_once);
}

#[test]
fn a_running_single_host_shard_keeps_its_generation_and_its_listed_free_disk_stays_unused() {
    for root in HISTORY {
        let report = run(&Config::single_loss(root, Case::Kept)).expect("a run that ends");
        assert_eq!(
            report.credit(),
            Verdict::Unrun(oracles::NO_CRASH),
            "root {root}"
        );
        assert_eq!(generations(&report), [3], "root {root}");
        assert_eq!(report.evidence.volumes, Volumes::default(), "root {root}");
    }
}

#[test]
fn a_host_that_is_cut_off_or_stopped_moves_nothing_until_its_instance_ends() {
    for case in [Case::CutOff, Case::Stopped] {
        history(case, |report, named| {
            assert_eq!(generations(report), [3], "{named}");
            assert_eq!(report.evidence.volumes, Volumes::default(), "{named}");
            assert_eq!(report.evidence.receipts[SINGLE], None, "{named}");
        });
    }
    history(Case::StoppedThenEnded, |report, named| {
        assert_moved_once(report, named);
        let ended = report.hosts.fired[1].expect("the instance's end");
        let decided = lost::decided(report, 6).expect("a decision");
        assert!(decided >= ended, "{named}: {decided} ahead of {ended}");
    });
}

#[test]
fn a_mark_written_ahead_of_the_row_s_leaving_moves_the_shard_once_a_later_loop_finds_a_disk() {
    history(Case::LateDisk, |report, named| {
        assert_moved_once(report, named);
        let fired = &report.hosts.fired;
        let (ended, listed) = (fired[0].expect("an end"), fired[2].expect("a listing"));
        let decided = lost::decided(report, 6).expect("a decision");
        assert!(decided < ended + lost::TERMINATED_ROUNDS, "{named}");
        let moves = lost::moves(report);
        assert!(moves[0].answered > listed, "{named}");
        assert_eq!(report.recon.restarts, 1, "{named}");
    });
}

#[test]
fn one_disk_serves_the_first_of_two_shards_and_the_shared_shard_behind_them_gets_its_volume() {
    history(Case::OneDisk, |report, named| {
        let of = |at: usize| {
            let history = &report.evidence.histories[at].1;
            history.last().expect("a record").generation.get()
        };
        assert_eq!((of(3), of(4), of(5)), (4, 4, 3), "{named}");
        let entered = report.recon.blockers.iter();
        let last = entered.rev().find(|(_, shard, ..)| *shard == 6);
        let blocker = last.map(|(_, _, blocker, _)| *blocker);
        assert_eq!(blocker, Some(Blocker::NoEligibleHost), "{named}");
    });
}

#[test]
fn a_disk_one_unit_too_small_takes_no_volume_record_and_the_report_prints_both_sizes() {
    history(Case::SmallDisk, |report, named| {
        assert_eq!(generations(report), [3], "{named}");
        let line = lost::line(report);
        let needed = lost::Disk::needed();
        let sizes = format!(
            "shard 6 NoDisk(Unfit {{ needed: {needed}, largest: Some({}) }})",
            needed - 1
        );
        assert!(line.contains(&sizes), "{named}: {line}");
        let phase = report.evidence.receipts[SINGLE]
            .as_ref()
            .map(|receipt| receipt.phase);
        assert_eq!(phase, Some(Phase::Open), "{named}");
        assert_eq!(report.evidence.replaced, [(0, 0)], "{named}");
    });
}

#[test]
fn a_disk_with_another_root_is_given_up_and_the_shard_serves_on_the_next_disk() {
    history(Case::ForeignRoot, |report, named| {
        assert_eq!(generations(report), [3, 4, 5], "{named}");
        assert_eq!(
            parks_of(report),
            [(4, MetadataOutcome::OtherDevice)],
            "{named}"
        );
        let served = report.shards[SINGLE].recoveries.last().expect("a recovery");
        assert_eq!((served.tenure.g, served.host.get()), (5, 1003), "{named}");
    });
}

#[test]
fn the_displaced_disk_back_in_the_new_slot_is_refused_and_the_recorded_disk_serves_on() {
    history(Case::OldDisk, |report, named| {
        assert_moved_once(report, named);
        let refused = [
            (3, MetadataOutcome::BlankDevice),
            (4, MetadataOutcome::OtherDevice),
        ];
        assert_eq!(parks_of(report), refused, "{named}");
        let last = report.shards[SINGLE].recoveries.last().expect("a recovery");
        assert_eq!(last.tenure.g, 4, "{named}");
    });
}

#[test]
fn the_recorded_disk_bound_again_behind_the_created_receipt_serves_on_and_a_neighbour_is_replaced()
{
    history(Case::Rebound, |report, named| {
        assert_eq!(generations(report), [3], "{named}");
        let phase = report.evidence.receipts[SINGLE]
            .as_ref()
            .map(|receipt| receipt.phase);
        assert!(
            matches!(phase, Some(Phase::Created(_))),
            "{named}: {phase:?}"
        );
        let last = report.shards[SINGLE].recoveries.last().expect("a recovery");
        assert_eq!(last.sweep, Some((8, 8)), "{named}");
        assert_eq!(report.volumes.cold, [5], "{named}");
    });
}

fn assert_lower_disk_unused(report: &Report, named: &str) {
    let lower = &report.config.scenario.disks()[0];
    assert_eq!(state_of(report, lower.volume), None, "{named}");
}

#[test]
fn two_loops_over_one_store_make_one_generation_and_leave_the_lower_disk_unused() {
    history(Case::TwoLoops, |report, named| {
        assert_moved_once(report, named);
        assert_lower_disk_unused(report, named);
    });
}

#[test]
fn a_loop_that_stops_at_each_write_leaves_one_generation_and_no_live_displaced_volume() {
    for case in Case::stops() {
        let report = passing(&Config::single_loss(1, case));
        let named = format!("{case:?}");
        assert_eq!(report.recon.crashed.len(), 1, "{named}");
        assert_moved_once(&report, &named);
        assert_lower_disk_unused(&report, &named);
        assert_eq!(report.evidence.replaced, [(1, 1)], "{named}");
    }
}
