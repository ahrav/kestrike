//! Cells 0 and 1 of [`Config::reaches`] hold single-host devices.

use super::driven::driven;
use super::tests::{assert_two_swept_recoveries, passing};
use super::*;
use crate::failover::records::{LabelState, Reach};

const REACHES: [Reach; 6] = [
    Reach::Instance,
    Reach::Attached,
    Reach::Shared,
    Reach::Shared,
    Reach::Shared,
    Reach::Shared,
];

fn commands_of_each_incarnation(shard: &ShardReport) -> Vec<usize> {
    let log = shard.supervised.iter();
    log.filter_map(|entry| match entry {
        supervised::Supervised::Recovered { commands, .. } => Some(*commands),
        _ => None,
    })
    .collect()
}

#[test]
fn owners_of_each_reach_restart_warm_and_no_single_host_device_takes_a_reservation_command() {
    for root in 1..=3 {
        let config = Config::reaches(root);
        let report = passing(&config);
        assert_eq!((report.takeovers, report.crashes), (0, 6), "root {root}");
        assert_two_swept_recoveries(&report, 8);
        let rows = report.shards.iter().zip(&report.evidence.histories);
        for ((shard, (_, history)), reach) in rows.zip(REACHES) {
            let named = format!("root {root} shard {}", shard.placement.shard.get());
            let tenures: Vec<u64> = shard.recoveries.iter().map(|r| r.tenure.a).collect();
            assert_eq!(tenures, [10, 12], "{named}");
            let seeded = history.first().expect("the seeded record");
            assert!(seeded.checkpoint.is_some(), "{named}");
            let kept = |record: &ShardRecord| {
                (record.reach, record.label, record.checkpoint)
                    == (reach, seeded.label, seeded.checkpoint)
            };
            assert!(history.iter().all(kept), "{named}: {history:?}");
            let booted = history.iter().rfind(|record| record.attempts == 5);
            let suffixes = booted.expect("the boot tenure's record").ancestry;
            assert!(!suffixes.as_slice().is_empty(), "{named}");
            let (label, standby) = (seeded.label.map(|label| label.state), seeded.standby);
            let commands = commands_of_each_incarnation(shard);
            assert_eq!(commands.len(), 2, "{named}");
            if reach == Reach::Shared {
                assert!(label.is_none() && standby.is_some(), "{named}");
                assert!(commands.iter().all(|&count| count > 0), "{named}");
                assert!(shard.reports > 0, "{named}");
            } else {
                let committed = Some(LabelState::Committed);
                assert_eq!((label, standby), (committed, None), "{named}");
                assert_eq!((commands, shard.reports), (vec![0, 0], 0), "{named}");
            }
        }
        assert_eq!(replay(&config, &report.recording()), Ok(report));
    }
}

#[test]
fn control_a_withheld_renewal_leaves_a_single_host_shard_down_with_a_blocker() {
    for at in 0..2 {
        let config = Config::reaches(1).hostile(Plant::RenewalWithheld, at);
        let mut report = run(&config).expect("a run that ends");
        assert!(report.planted, "index {at}");
        for (index, shard) in report.shards.iter().enumerate() {
            let held = index == at as usize;
            assert_eq!(shard.recoveries.is_empty(), held, "index {index}");
            assert_eq!(shard.blockers.len(), 2 * usize::from(held), "index {index}");
            let holds = |blocker: &String| blocker.starts_with("Held");
            assert!(shard.blockers.iter().all(holds), "{:?}", shard.blockers);
        }
        report.config.profile = Profile::Legal;
        let rule =
            "a shard of a legal run did not complete its boot and its restart after the crash";
        let incomplete = Verdict::Fail(rule, format!("shard {}", at + 1));
        assert_eq!(report.credit(), incomplete);
    }
    let shared = Config::reaches(1).hostile(Plant::RenewalWithheld, 2);
    let report = run(&shared).expect("a run that ends");
    assert!(!report.planted, "a shared shard's tenure takes no handle");
    assert_two_swept_recoveries(&report, 8);
}

#[test]
fn control_a_silent_single_host_shard_fails_the_settle_verdict() {
    for at in 0..2 {
        let config = Config::reaches(1).hostile(Plant::SilentBlocker, at);
        let report = run(&config).expect("a run that ends");
        assert!(report.planted, "index {at}");
        let rule = "a shard neither serves with a standby nor reports a blocker";
        let silent = Verdict::Fail(rule, format!("shard {}", at + 1));
        assert_eq!(report.verdicts.settles, silent);
        assert_eq!(report.credit(), silent);
    }
}

#[test]
#[should_panic(expected = "took a reservation command")]
fn control_a_report_over_a_single_host_device_that_logged_a_reservation_command_panics() {
    let config = Config::reaches(1);
    driven(
        &config,
        (&[0], &[]),
        |_| {},
        |driven| {
            let cell = &driven.fleet.cells[0];
            let register = crate::storage::ReservationCommand::Register { new: cell.pair.key };
            let mut table = cell.world.reservation.borrow_mut();
            table.log.push(register);
            table.issuers.push(cell.pair);
            drop(table);
            driven.judged()
        },
    );
}

#[test]
fn a_single_host_shard_is_served_only_inside_its_record_window() {
    for at in 0..2 {
        let config = Config::reaches(1);
        let read = driven(
            &config,
            (&[at], &[]),
            |_| {},
            |mut driven| {
                let cell = &driven.fleet.cells[at];
                let record = cell.record_read();
                let serving = driven.live[at].as_mut().expect("a live tenure");
                let inside = serves(cell, serving, &record);
                serving.pause(WINDOW / ROUND_US + 1);
                let state = serving.owner.authority_report().state;
                (inside, state, serves(cell, serving, &record))
            },
        );
        assert_eq!(read, (true, State::Serving, false), "index {at}");
    }
}
