use std::ffi::OsString;
use std::fs::File;
use std::io::PipeReader;

use serde_json::Value;

use super::agent::Sealer;
use super::frames::{self, Next};
use super::record::{Record, emptied_in_place, reset_files};
use super::tests::{Stage, carried, held_restart, sealed, sealer_over};
use super::volumes::Volumes;
use crate::failover::records::VolumeId;
use crate::failover::report::alarm_tests::controls::{self, Step};
use crate::failover::report::alarm_tests::{Deltas, Fired, Input, catalog, evaluate};
use crate::failover::report::tests::view;
use crate::failover::report::{
    Ended, HostReport, MAX_ENTRIES, Phase, Recovery, VolumeEntry, Withdrawal,
};
use crate::failover::serving::State;
use crate::host::duties::STATUS_US;
use crate::host::gone::{Gone, Named};
use crate::host::link::{Incarnation, Status};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};

const DRIVE: &str = "vol-0123456789abcd";
const STEP_US: u64 = 10_000_000;

fn incarnation(value: u64) -> Incarnation {
    Incarnation::new(value).unwrap()
}

fn ranges(count: usize) -> Vec<VolumeId> {
    let named = |at| VolumeId::new(&format!("{DRIVE}{count}{at}")).unwrap();
    (0..count).map(named).collect()
}

struct Host {
    stage: Stage,
    sealer: Sealer,
    record: Record,
    volumes: Volumes,
    ranges: Vec<VolumeId>,
    read: PipeReader,
    write: File,
    turns: u64,
}

impl Host {
    fn new(tag: &str, count: usize) -> Self {
        let stage = Stage::keyed(tag);
        let (sealer, record, cell) = sealer_over(&stage);
        let ranges = ranges(count);
        let (read, write) = frames::pipe().unwrap();
        Self {
            volumes: Volumes::of(VolumeId::new(DRIVE).unwrap(), &cell, &ranges),
            stage,
            sealer,
            record,
            ranges,
            read,
            write: File::from(write),
            turns: 0,
        }
    }

    fn own(&self, at: usize, entry: VolumeEntry, run: u64) -> Status {
        let (volume, shard) = (self.ranges[at], Shard::new(at as u32 + 1).unwrap());
        let phase = entry.phase.unwrap_or(match entry.serving {
            Some(State::Serving) => Phase::Serving,
            Some(State::Withdrawn) => Phase::Withdrawn,
            _ => Phase::Recovering,
        });
        let entry = VolumeEntry {
            volume,
            shard,
            ..entry
        };
        Status {
            tenure: entry.tenure.filter(|_| phase != Phase::Parked),
            entry: Some(entry),
            ended: entry.ended,
            ..Status::idle(shard, volume, (7, incarnation(run)), phase)
        }
    }

    fn turn(&mut self, statuses: &[Status]) -> HostReport {
        let at_us = (self.turns + 1) * STEP_US;
        self.turn_at(statuses, at_us)
    }

    /// [`Host::turn`] at the reading `at_us` of the boot clock, which stands behind the turn before it.
    fn turn_at(&mut self, statuses: &[Status], at_us: u64) -> HostReport {
        for status in statuses {
            frames::write(status, &mut self.write).expect("an empty pipe has room for one status");
            self.reads();
        }
        self.turns += 1;
        let turned = self
            .sealer
            .turn(&self.volumes.cells(), &mut self.record, at_us);
        turned.sealed.expect("a report is due each turn");
        let report = sealed(&self.stage).expect("a report behind each turn");
        assert_eq!(report.sequence, self.turns);
        report
    }

    fn reads(&mut self) {
        while let Next::Frame(frame) = frames::next(&mut self.read) {
            let status = frame.expect("a frame of this link version");
            match self.volumes.admit(&status, incarnation(1)) {
                Ok((relayed, _)) => {
                    relayed.cell.start_sent();
                    assert!(relayed.cell.publish(*status));
                    relayed.changed(&status);
                }
                Err(dropped) => panic!("{dropped}"),
            }
        }
    }

    fn record(&mut self, statuses: &[Status]) -> Input {
        let report = self.turn(statuses);
        Input::Record {
            at_us: self.turns * STEP_US,
            source: "report",
            view: view(&report),
        }
    }

    fn series(&self, at: usize) -> String {
        format!("{}/\"{}\"", at + 1, self.ranges[at].as_str())
    }
}

fn entry_rows() -> Vec<Value> {
    let read = |row: &&Value| {
        row["source"] == "report" && row["signal"].as_str().unwrap().starts_with("entries.")
    };
    let catalog = catalog();
    let rows = catalog["rows"].as_array().unwrap();
    rows.iter().filter(read).cloned().collect()
}

const SCHEMA_BELOW_13: [&str; 2] = ["read-failed-byte", "write-failed-byte"];

fn met_rows() -> Vec<Value> {
    let rows = entry_rows();
    let count = rows.len();
    let met = |row: &Value| !SCHEMA_BELOW_13.contains(&row["id"].as_str().unwrap());
    let met: Vec<Value> = rows.into_iter().filter(met).collect();
    assert_eq!((count - met.len(), count >= 55), (2, true), "{count} rows");
    met
}

fn own_entries(row: &Value, name: &str) -> Vec<VolumeEntry> {
    let history = controls::history(row, row[name].as_str().unwrap());
    let own = |step: Step| match step {
        Step::Report { entries, .. } => entries[0],
        other => panic!("{}: {other:?}", row["id"]),
    };
    history.into_iter().map(own).collect()
}

fn as_published(entries: Vec<VolumeEntry>) -> Vec<(VolumeEntry, u64)> {
    let Some(exit) = entries[0].ended_exit else {
        return entries.into_iter().map(|entry| (entry, 2)).collect();
    };
    let ended = VolumeEntry {
        exit: Some(exit.exit),
        withdrawal: exit.withdrawal,
        serving: Some(State::Withdrawn),
        ended_exit: None,
        ..entries[0]
    };
    let next = VolumeEntry {
        tenure: Some((
            ShardGeneration::new(1).unwrap(),
            ActivatedEpoch::new(4).unwrap(),
        )),
        ended_exit: None,
        ..entries[0]
    };
    let behind = entries.iter().skip(1).map(|_| (next, 3));
    std::iter::once((ended, 2)).chain(behind).collect()
}

const RUNS: u64 = 10;

fn at_round(entry: VolumeEntry, run: u64, round: u64) -> (VolumeEntry, u64) {
    let later = |(generation, epoch): (ShardGeneration, ActivatedEpoch)| {
        let epoch = u64::from(epoch.get()) + 2 * RUNS * round;
        (generation, ActivatedEpoch::new(epoch as u32).unwrap())
    };
    let entry = VolumeEntry {
        tenure: entry.tenure.map(later),
        ..entry
    };
    (entry, run + RUNS * round)
}

fn fired_beside(host: &mut Host, row: &Value, at_fault: usize, round: u64) -> Vec<Fired> {
    let id = row["id"].as_str().unwrap();
    let fault = as_published(own_entries(row, "control"));
    let clean = as_published(own_entries(row, "clean"));
    assert_eq!(fault.len(), clean.len(), "{id}: one report for both ranges");
    let inputs: Vec<Input> = (fault.iter().zip(&clean))
        .map(|(fault, clean)| {
            let statuses = [0, 1].map(|at| {
                let (entry, run) = if at == at_fault { fault } else { clean };
                let (entry, run) = at_round(*entry, *run, round);
                host.own(at, entry, run)
            });
            let record = host.record(&statuses);
            let Input::Record { view, .. } = &record else {
                panic!("a record");
            };
            let held = view["entries"].as_array().unwrap().len();
            assert_eq!(held, 2, "{id}: each range has its entry");
            record
        })
        .collect();
    evaluate(row, &inputs, Deltas::ResetAware)
}

#[test]
fn each_row_on_an_entry_fires_for_the_range_at_fault_and_leaves_its_neighbour_quiet() {
    let judged = met_rows();
    let mut host = Host::new("range-rows", 2);
    let rounds = judged.iter().flat_map(|row| [(row, 0), (row, 1)]);
    for (round, (row, at_fault)) in (0..).zip(rounds) {
        let id = row["id"].as_str().unwrap();
        let fired = fired_beside(&mut host, row, at_fault, round);
        assert_eq!(fired.len(), 1, "{id} for range {at_fault}: {fired:?}");
        let range = host.series(at_fault);
        assert!(
            fired[0].series.ends_with(&range),
            "{id} names {range}: {fired:?}"
        );
        assert_eq!(Some(fired[0].severity), row["severity"].as_str(), "{id}");
    }
}

#[test]
fn a_report_holds_the_whole_entry_of_each_of_a_drive_s_eight_owners() {
    assert!(ranges(8).len() <= MAX_ENTRIES);
    let mut host = Host::new("range-eight", 8);
    let rows = met_rows();
    let statuses: Vec<Status> = (0..8)
        .map(|at| {
            let entry = own_entries(&rows[3 * at], "clean")[0];
            host.own(at, entry, 2 + at as u64)
        })
        .collect();
    let report = host.turn(&statuses);
    let wanted: Vec<VolumeEntry> = statuses.iter().map(carried).collect();
    assert_eq!(report.entries, wanted);
}

const LASTING: [&str; 27] = [
    "store-regression",
    "store-instance-change",
    "retirement-requested",
    "hold-recorded-holder",
    "hold-no-holder",
    "hold-device",
    "hold-store",
    "unknown-recovery-write",
    "suffix-only",
    "load-refused",
    "load-refused-clock",
    "enumeration-foreign",
    "registrant-foreign",
    "retention-damage",
    "volume-slot-bound",
    "chain-at-cap",
    "exit-stuck",
    "coverage-page-near-cap",
    "coverage-saturated",
    "withdrawn-unverified",
    "withdrawn-regression",
    "fresh-refused",
    "unit-disputed",
    "block-disputed",
    "record-uncompletable",
    "holds-refused",
    "connect-slow",
];

const ONCE_A_TENURE: [&str; 4] = [
    "first-hit-slow",
    "recovery-stuck",
    "suffix-flush-lag",
    "checkpoint-stale",
];

#[test]
fn an_owner_that_starts_no_more_pages_for_its_end_and_for_no_duty_that_only_a_running_owner_owes() {
    let mut host = Host::new("range-gone", 2);
    let rows = entry_rows();
    let gone = Gone {
        label: Some(Ended::Fault),
        incarnation: None,
    };
    let sound = own_entries(&rows[0], "clean")[0];
    let mut lasting = Vec::new();
    for (round, row) in (0..).zip(&met_rows()) {
        let id = row["id"].as_str().unwrap();
        let fault = *as_published(own_entries(row, "control")).last().unwrap();
        let (entry, run) = at_round(fault.0, fault.1, round);
        let last = host.own(0, entry, run);
        let (beside, run) = at_round(sound, 2, round);
        let beside = host.own(1, beside, run);
        host.turn(&[last, beside]);
        let named = Named {
            shard: last.shard,
            volume: last.volume,
            process: incarnation(1),
        };
        let stands = gone.status(Some(&last), named).unwrap();
        let inputs: Vec<Input> = (0..91).map(|_| host.record(&[stands, beside])).collect();
        for other in &rows {
            let fired = evaluate(other, &inputs, Deltas::ResetAware);
            let named = fired
                .iter()
                .filter(|on| on.series.ends_with(&host.series(0)));
            assert_eq!(named.count(), fired.len(), "{id}: the neighbour is quiet");
            let other = other["id"].as_str().unwrap();
            match other {
                "owner-ended-fault" => assert_eq!(fired.len(), 1, "{id}: {fired:?}"),
                _ if fired.is_empty() => {}
                _ if ONCE_A_TENURE.contains(&other) => {}
                _ => lasting.push(other.to_owned()),
            }
        }
    }
    lasting.sort();
    lasting.dedup();
    let mut wanted = LASTING.map(str::to_owned).to_vec();
    wanted.sort();
    assert_eq!(lasting, wanted);
}

#[test]
fn a_process_that_ended_by_a_fault_pages_once_for_each_range_and_not_again_behind_a_later_start() {
    let mut host = Host::new("range-word", 2);
    let rows = entry_rows();
    let fault = rows.iter().find(|row| row["id"] == "owner-ended-fault");
    let labelled = |ended| VolumeEntry {
        ended: Some(ended),
        ..own_entries(&rows[0], "clean")[0]
    };
    let inputs: Vec<Input> = (0..6)
        .map(|at| {
            let first = host.own(0, labelled(Ended::Fault), 2);
            let (entry, run) = match at {
                0..3 => (labelled(Ended::Fault), 2),
                _ => at_round(labelled(Ended::Stopped), 2, 1),
            };
            let second = host.own(1, entry, run);
            host.record(&[first, second])
        })
        .collect();
    let fired = evaluate(fault.unwrap(), &inputs, Deltas::ResetAware);
    assert_eq!(fired.len(), 2, "{fired:?}");
    for (at, fired) in fired.iter().enumerate() {
        assert_eq!(fired.at_us, STEP_US, "the first report");
        assert!(fired.series.ends_with(&host.series(at)), "{fired:?}");
    }
}

#[test]
fn a_range_silent_in_three_lives_of_the_child_counts_as_unstarted_beside_its_serving_neighbour() {
    let mut host = Host::new("range-unstarted", 2);
    let entry = own_entries(&met_rows()[0], "clean")[0];
    let life = |host: &mut Host, run: u64, sends: &[usize]| {
        host.volumes.started();
        let status = |at: &usize| host.own(*at, entry, run);
        let statuses: Vec<Status> = sends.iter().map(status).collect();
        let report = host.turn(&statuses);
        host.volumes.ended_unsent();
        report.host.unstarted_owners
    };
    let read: Vec<_> = (2..6).map(|run| life(&mut host, run, &[0])).collect();
    assert_eq!(read, [Some(0), Some(0), Some(0), Some(1)]);
    assert_eq!(life(&mut host, 6, &[0, 1]), Some(0), "the range sent one");
    let silent: Vec<_> = (7..11).map(|run| life(&mut host, run, &[])).collect();
    assert_eq!(silent, [Some(0), Some(0), Some(0), Some(2)]);

    let mut parked = Host::new("range-rests", 2);
    parked.volumes.starts_rest();
    assert_eq!(life(&mut parked, 2, &[]), Some(2), "no child starts again");
    let mut unspawned = Host::new("range-unspawned", 2);
    (0..3).for_each(|_| unspawned.volumes.start_ended_unsent());
    assert_eq!(life(&mut unspawned, 2, &[]), Some(2));
}

/// A reset's emptied record leaves the fresh entry of each range of a shared drive, and a later status
/// brings its own. A sealer over two ranges takes a serving status of each in one turn and seals both
/// entries. The record is then emptied in place, by the two functions a reset empties it by. The turn one
/// status period behind the statuses' receipt reads the emptying and seals both entries as the statuses
/// gave them; the next turn, twenty status periods behind the receipt, seals none; and a later status of the second
/// range seals that range's entry alone. A sealer that kept the status of its first range alone would seal
/// one entry in the turn that reads the emptying, one that dropped each range's row there would seal none,
/// and one that kept a status past its three status periods would seal an entry in the turn behind them.
#[test]
fn a_reset_s_emptied_record_leaves_the_fresh_entry_of_each_range_and_a_later_status_brings_its_own()
{
    let mut host = Host::new("range-reset", 2);
    let command = [OsString::from("owner"), OsString::from("run")];
    let written = host
        .record
        .started(incarnation(2), 1, (7, None, None), &command);
    written.expect("the child's start line");
    let entry = own_entries(&met_rows()[0], "clean")[0];
    let both = [0, 1].map(|at| host.own(at, entry, 2));
    let carries = both.map(|status| carried(&status));
    assert_eq!(host.turn(&both).entries, carries);
    let files = reset_files(host.record.state(), &[]).expect("the record's file");
    emptied_in_place(files).expect("the emptying");
    let behind = host.turn_at(&[], STEP_US + STATUS_US);
    assert_eq!(behind.entries, carries, "the turn that reads the emptying");
    assert_eq!(host.turn(&[]).entries, [] as [VolumeEntry; 0]);
    let next = host.own(1, entry, 3);
    assert_eq!(host.turn(&[next]).entries, [carried(&next)]);
}

/// A reset of a shared drive ends the latch of each of its ranges with the count that runs on it. A sealer
/// over two ranges takes the final status of a restart that held of each in its first turn, the turns
/// standing ten seconds apart under the product's grace of 60 s, and its report carries an entry of both. In
/// the second turn the first range's next child publishes a `Starting` status labelled `held`, which starts
/// the restart grace on that range's latch, and the shell tells the agent of a refused frame of the second
/// range's next child, which starts a notice's count on the other. The record is then emptied in place, by
/// the two functions a reset empties it by, and the third turn, which reads the emptying, seals no entry:
/// both latches ended. In the fourth turn a later child's final held status of each range latches anew, and
/// the reports of the turns through the tenth carry an entry of both, the ninth and the tenth standing past
/// the end of the counts that ran ahead of the reset. A sealer whose reset ended the latch of one range
/// alone would seal an entry in the third turn, and one whose reset left a range's count running would seal
/// no entry of that range from the ninth turn on.
#[test]
fn a_reset_of_a_shared_drive_ends_each_range_s_latch_with_the_count_that_runs_on_it() {
    let mut host = Host::new("range-reset-latches", 2);
    let command = [OsString::from("owner"), OsString::from("run")];
    let written = host
        .record
        .started(incarnation(2), 1, (7, None, None), &command);
    written.expect("the child's start line");
    let place = |host: &Host, at: usize| (host.ranges[at], Shard::new(at as u32 + 1).unwrap());
    let held = |host: &Host, at: usize, run: u64| {
        let status = held_restart(&host.stage, incarnation(run), 1);
        let (volume, shard) = place(host, at);
        let own = |entry| VolumeEntry {
            volume,
            shard,
            ..entry
        };
        Status {
            volume,
            shard,
            entry: status.entry.map(own),
            ..status
        }
    };
    let of = |report: HostReport| -> Vec<VolumeId> {
        let volume = |entry: &VolumeEntry| entry.volume;
        report.entries.iter().map(volume).collect()
    };
    let both = host.ranges.clone();
    let first = [0, 1].map(|at| held(&host, at, 2));
    assert_eq!(of(host.turn(&first)), both, "the held statuses latch");
    let (volume, shard) = place(&host, 0);
    let labelled = Status {
        ended: Some(Ended::Held),
        ..Status::idle(shard, volume, (7, incarnation(3)), Phase::Starting)
    };
    host.sealer.unread(host.ranges[1], incarnation(3));
    assert_eq!(of(host.turn(&[labelled])), both, "a count runs on each");
    let files = reset_files(host.record.state(), &[]).expect("the record's file");
    emptied_in_place(files).expect("the emptying");
    let none: [VolumeId; 0] = [];
    assert_eq!(of(host.turn(&[])), none, "the turn that reads the emptying");
    let anew = [0, 1].map(|at| held(&host, at, 4));
    assert_eq!(of(host.turn(&anew)), both, "turn 4");
    for turn in 5..=10 {
        assert_eq!(of(host.turn(&[])), both, "turn {turn}");
    }
}

#[test]
fn a_range_s_line_takes_a_cause_and_a_count_of_late_reports_from_its_own_entry_alone() {
    let mut host = Host::new("range-own", 2);
    let clean = own_entries(&met_rows()[0], "clean")[0];
    let withdrawn = VolumeEntry {
        serving: Some(State::Withdrawn),
        withdrawal: Some(Withdrawal::Suspend),
        reports_late: Some(4),
        phase: Some(Phase::Withdrawn),
        ..clean
    };
    let own = host.own(1, withdrawn, 2);
    let theirs = Status {
        entry: own.entry.map(|entry| VolumeEntry {
            volume: host.ranges[0],
            shard: Shard::new(1).unwrap(),
            reports_late: Some(9),
            ..entry
        }),
        ..own
    };
    let late = |host: &Host| {
        host.volumes
            .late()
            .iter()
            .map(|(_, late)| *late)
            .collect::<Vec<_>>()
    };
    let (relayed, _) = host.volumes.admit(&theirs, incarnation(1)).ok().unwrap();
    assert_eq!(
        relayed.changed(&theirs),
        Some(None),
        "the line has no cause"
    );
    assert_eq!(late(&host), [None, None]);
    let (relayed, _) = host.volumes.admit(&own, incarnation(1)).ok().unwrap();
    assert_eq!(relayed.changed(&own), Some(Some(Withdrawal::Suspend)));
    assert_eq!(late(&host), [None, Some(4)]);
    let (relayed, _) = host.volumes.admit(&theirs, incarnation(1)).ok().unwrap();
    assert_eq!(relayed.changed(&theirs), None);
    assert_eq!(
        late(&host),
        [None, Some(4)],
        "the neighbour's count is not taken"
    );
}

#[test]
fn a_start_that_ended_ahead_of_its_first_status_adds_no_recovery_attempt_to_its_range_s_count() {
    let mut host = Host::new("range-attempts", 2);
    let clean = own_entries(&met_rows()[0], "clean")[0];
    let tried = |attempts| VolumeEntry {
        recovery: Recovery {
            attempts: Some(attempts),
            ..clean.recovery
        },
        ..clean
    };
    let named = Named {
        shard: Shard::new(2).unwrap(),
        volume: host.ranges[1],
        process: incarnation(7),
    };
    let last = host.own(1, tried(1), 8);
    let refused = [9, 10].map(|start| {
        let gone = Gone {
            label: Some(Ended::Fault),
            incarnation: Some(incarnation(start)),
        };
        gone.status(Some(&last), named).unwrap()
    });
    let recovered = host.own(1, tried(2), 11);
    let counts = [last, refused[0], refused[0], refused[1], recovered].map(|status| {
        let report = host.turn(&[status]);
        let entry = report
            .entries
            .iter()
            .find(|entry| entry.volume == named.volume);
        entry.unwrap().recovery.attempts
    });
    assert_eq!(counts, [Some(1), Some(1), Some(1), Some(1), Some(3)]);
}
