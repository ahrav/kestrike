//! Each case runs one end of an accepted planned request as a linked tenure of the transfer harness and replays
//! the tenure's statuses to a host agent. The agent takes one status a turn, seals one report a period, and
//! takes the successor's `Starting` status one supervisor backoff after the tenure's last status.

use std::cell::RefCell;

use super::*;
use crate::failover::arbiter::Partition;
use crate::failover::detect::tests::{bounds as watch_bounds, clock};
use crate::failover::planned::Deadline;
use crate::failover::records::Host;
use crate::failover::report::alarm_tests::{
    Deltas, catalog, controls, evaluate, fired_on_entries, signal_on_entry,
};
use crate::failover::report::{
    Ended, ExitStatus, HostState, Phase, Reader, RecoveryStatus, Restart, Resume, VolumeEntry,
};
use crate::failover::retire::Stale;
use crate::failover::sim::host;
use crate::failover::takeover::tests::{c_host, designate};
use crate::host::HostGate;
use crate::host::agent::tests::{boot_of, keys, reader_key, reporting};
use crate::host::agent::{Agent, Inputs as Turn, STALE_US, Synced};
use crate::host::duties::STATUS_US;
use crate::host::link::tests::run;
use crate::host::link::{Link, Status};
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};

/// The replay schedules agent turns `TURN_US` apart.
const TURN_US: u64 = 250_000;
/// A replay runs for `SPAN_US` after the successor's `Starting` status.
const SPAN_US: u64 = 20_000_000;
const ROWS: [&str; 3] = ["exit-restarting", "exit-stuck", "handoff-due"];

struct End {
    name: &'static str,
    volume: fn() -> Volume,
    request: Request,
    answer: Answer,
    built: Built,
    deadline: fn() -> Deadline,
}

struct Ran {
    statuses: Vec<Status>,
    left: Requested,
    before: ShardRecord,
}

fn long() -> Deadline {
    super::super::roll_tests::deadline()
}

fn one_microsecond() -> Deadline {
    Deadline::new(1).unwrap()
}

fn unnamed() -> Volume {
    let volume = warm();
    designate(&volume.0, None);
    volume
}

const NO_CAPTURE: Built = Built {
    capturing: false,
    rolling: false,
};

/// Runs the linked tenure of `end` and collects every status its link's cell held after a turn.
fn tenure(end: &End) -> Ran {
    let link: &'static Link = Box::leak(Box::default());
    let statuses = RefCell::new(Vec::new());
    let take = || statuses.borrow_mut().extend(link.status.take());
    let volume = (end.volume)();
    let before = record_of(&volume.0);
    let left = requested_with(
        (volume, end.request, at_open),
        end.answer,
        end.built,
        (end.deadline)(),
        |slot| {
            let duties = slot.take().unwrap().linked(super::super::Linked {
                link,
                run: run(7),
                status_us: 1,
                recovery: Some(RecoveryStatus::NO_ATTEMPT),
                ended: None,
            });
            *slot = Some(duties);
        },
        |_| take(),
    );
    take();
    Ran {
        statuses: statuses.into_inner(),
        left,
        before,
    }
}

struct Sealed {
    entries: Vec<VolumeEntry>,
    host: HostState,
}

struct Watcher {
    agent: Agent,
    placement: [(Host, Partition); 4],
    record: ShardRecord,
    now: u64,
    reports: Vec<Sealed>,
}

impl Watcher {
    fn new(record: ShardRecord, period_us: u64) -> Self {
        let own = record.owner;
        let peers = [c_host(), host(21), host(22)];
        let agent = Agent::new(
            &HostGate::qualified(),
            (own, boot_of(own), 1_000),
            watch_bounds(),
            keys(own, &peers),
            reporting(own, period_us),
        )
        .unwrap();
        Self {
            agent,
            placement: [own, c_host(), host(21), host(22)].map(|host| (host, Partition(1))),
            record,
            now: 0,
            reports: Vec::new(),
        }
    }

    fn turn(&mut self, statuses: &[Status]) {
        self.now += TURN_US;
        let records = [self.record];
        let inputs = Turn {
            statuses,
            sync: Some(Synced {
                records: &records,
                placement: &self.placement,
            }),
            clock: clock(self.now),
            ..Turn::NONE
        };
        let out = self.agent.turn(self.now, inputs);
        assert!(out.refused.is_empty(), "{:?}", out.refused);
        if let Some(report) = out.report {
            let report = Reader::default().accept(&report, reader_key).unwrap();
            self.reports.push(Sealed {
                entries: report.entries.clone(),
                host: report.host,
            });
        }
    }

    fn pass(&mut self, span_us: u64) {
        for _ in 0..span_us / TURN_US {
            self.turn(&[]);
        }
    }
}

fn policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 0,
        start_us: 0,
        tries: PUBLISH_TRIES,
    };
    Policy::new(terms, None).unwrap()
}

fn fired(reports: &[Sealed]) -> [usize; 3] {
    let steps: Vec<controls::Step> = (reports.iter())
        .map(|report| controls::Step::Report {
            host: 1,
            state: Box::new(report.host),
            entries: report.entries.clone(),
        })
        .collect();
    let (inputs, refused) = controls::sealed(&steps);
    assert_eq!(refused, []);
    let catalog = catalog();
    ROWS.map(|id| {
        let row = (catalog["rows"].as_array().unwrap().iter())
            .find(|row| row["id"] == id)
            .unwrap();
        evaluate(row, &inputs, Deltas::ResetAware).len()
    })
}

fn letter(status: ExitStatus) -> char {
    match status {
        ExitStatus::Received => 'c',
        ExitStatus::Draining => 'd',
        ExitStatus::Withdrawn => 'w',
        ExitStatus::Waiting => 'g',
        ExitStatus::Exited => 'x',
        ExitStatus::Resumed(_) => 'u',
        ExitStatus::Restarting(Restart::TransferRefused) => 'f',
        ExitStatus::Restarting(_) => 'r',
    }
}

fn exit_of(status: &Status) -> Option<ExitStatus> {
    status
        .entry
        .and_then(|entry| entry.exit)
        .map(|exit| exit.status)
}

/// Keeps the last status of each run of statuses that share a phase and an exit status.
fn changes(statuses: &[Status]) -> Vec<Status> {
    let key = |status: &Status| (status.phase, exit_of(status));
    let mut kept: Vec<Status> = Vec::new();
    for status in statuses {
        match kept.last_mut() {
            Some(last) if key(last) == key(status) => *last = *status,
            _ => kept.push(*status),
        }
    }
    kept
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Take {
    /// The agent takes the tenure's last status alone.
    Last,
    /// The agent takes each change of phase or exit status on a turn of its own.
    Changes,
}

fn replay(
    ran: &Ran,
    period_us: u64,
    phase_us: u64,
    take: Take,
    backoff_us: Option<u64>,
) -> Vec<Sealed> {
    let mut watcher = Watcher::new(ran.before, period_us);
    watcher.pass(phase_us);
    let serves_on = matches!(ran.left.status, Some(ExitStatus::Resumed(_)));
    let all = changes(&ran.statuses);
    let resumed = |status: &Status| {
        status.phase == Phase::Serving && matches!(exit_of(status), Some(ExitStatus::Resumed(_)))
    };
    let end = match serves_on {
        true => all.iter().rposition(resumed).expect("a serving status") + 1,
        false => all.len(),
    };
    let fed = match take {
        Take::Last => &all[end - 1..end],
        Take::Changes => &all[..end],
    };
    for (at, status) in fed.iter().enumerate() {
        if at + 1 == fed.len() && !serves_on {
            watcher.record = ran.left.record;
        }
        watcher.turn(&[*status]);
    }
    let last = fed[fed.len() - 1];
    if serves_on {
        for round in 1..=SPAN_US / STATUS_US {
            watcher.pass(STATUS_US - TURN_US);
            let next = Status {
                completions: last.completions + round,
                ..last
            };
            watcher.turn(&[next]);
        }
    } else {
        if let Some(backoff_us) = backoff_us {
            watcher.pass(backoff_us - TURN_US);
            let starting = Status {
                ended: Some(Ended::from(&ran.left.exit)),
                ..Status::idle(last.shard, last.volume, run(8), Phase::Starting)
            };
            watcher.turn(&[starting]);
        }
        watcher.pass(SPAN_US);
    }
    watcher.reports
}

fn carried(reports: &[Sealed], record: &ShardRecord) -> String {
    (reports.iter())
        .map(|report| {
            let own = (report.entries.iter()).find(|entry| entry.shard == record.shard);
            match own.map(|entry| entry.exit.map(|exit| exit.status)) {
                Some(Some(status)) => letter(status),
                Some(None) => 'e',
                None => '-',
            }
        })
        .collect()
}

fn self_targeted(record: &ShardRecord) -> Vec<u8> {
    sealed(
        record,
        Kind::Transfer {
            target: record.owner,
        },
        1,
    )
}

fn ends() -> Vec<End> {
    let end = |name, request: Request, answer| End {
        name,
        volume: warm,
        request,
        answer,
        built: Built::BOTH,
        deadline: long,
    };
    vec![
        end("transfer/commit", transfer_request, Answer::Commit),
        end(
            "transfer/unknown-committed",
            transfer_request,
            Answer::Unknown { commit: true },
        ),
        end(
            "transfer/unknown-uncommitted",
            transfer_request,
            Answer::Unknown { commit: false },
        ),
        end("transfer/moved", transfer_request, Answer::Moved),
        end("transfer/taken-over", transfer_request, Answer::TakenOver),
        end("transfer/denied", transfer_request, Answer::Denied),
        end("transfer/skewed", transfer_request, Answer::Skewed),
        end("restart/commit", restart_request, Answer::Commit),
        End {
            deadline: one_microsecond,
            ..end("transfer/deadline", transfer_request, Answer::Commit)
        },
        End {
            volume: unnamed,
            ..end("restart/no-standby", restart_request, Answer::Commit)
        },
        End {
            built: NO_CAPTURE,
            ..end("transfer/no-capture", transfer_request, Answer::Commit)
        },
        End {
            built: NO_CAPTURE,
            ..end("restart/no-capture", restart_request, Answer::Commit)
        },
        end("transfer/self-target", self_targeted, Answer::Commit),
    ]
}

fn label(entry: VolumeEntry) -> String {
    if entry.exit.is_none() {
        return "no-exit".to_owned();
    }
    let value = signal_on_entry("exit-restarting", entry);
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

#[test]
fn each_end_of_an_accepted_request_is_sealed_by_the_phase_of_the_report() {
    for end in ends() {
        let ran = tenure(&end);
        let name = end.name;
        let trace: Vec<String> = (changes(&ran.statuses).iter())
            .map(|status| {
                let exit = status.entry.map_or_else(|| "no-entry".to_owned(), label);
                format!("{:?}:{exit}", status.phase)
            })
            .collect();
        let last = ran.statuses.last().expect("a published status");
        println!(
            "END\t{name}\texit={:?}\tstarted={:?}\tdrained={}\tlast={}\towner={}->{}\tE={}->{}\tstatuses={}\ttrace={}",
            ran.left.exit,
            ran.left.started,
            ran.left.drained,
            last.entry.map_or_else(|| "no-entry".to_owned(), label),
            ran.before.owner.get(),
            ran.left.record.owner.get(),
            ran.before.attempts,
            ran.left.record.attempts,
            ran.statuses.len(),
            trace.join(","),
        );
        let backoffs = [
            Some(policy().backoff_us(0)),
            Some(policy().backoff_us(4)),
            None,
        ];
        for (take, backoff_us) in [Take::Last, Take::Changes]
            .into_iter()
            .flat_map(|take| backoffs.map(|backoff_us| (take, backoff_us)))
        {
            for period_us in [1_000_000, 3_250_000, 5_000_000, 10_000_000] {
                let phases = period_us / TURN_US;
                let (mut handled, mut refused, mut resumed) = (0, 0, 0);
                let (mut tickets, mut most, mut least) = ([0_usize; 3], 0, usize::MAX);
                for phase in 0..phases {
                    let reports = replay(&ran, period_us, phase * TURN_US, take, backoff_us);
                    let seen = carried(&reports, &ran.before);
                    let labels = seen.matches(|c| c != '-' && c != 'e').count();
                    most = most.max(labels);
                    least = least.min(labels);
                    handled += usize::from(seen.contains(['w', 'g', 'x']));
                    refused += usize::from(seen.contains('f'));
                    resumed += usize::from(seen.contains('u'));
                    let fired = fired(&reports);
                    for (total, count) in tickets.iter_mut().zip(fired) {
                        *total += count;
                    }
                    if phase == 0 || phase == phases - 1 {
                        let head: String = seen.chars().take(16).collect();
                        println!(
                            "RUN\t{name}\t{take:?}\t{backoff_us:?}\t{period_us}\tphase={phase}\t{head}\t{fired:?}"
                        );
                    }
                }
                println!(
                    "SUM\t{name}\t{take:?}\tbackoff={backoff_us:?}\t{period_us}\tphases={phases}\thandled={handled}\trefused={refused}\tresumed={resumed}\tlabels={least}..{most}\ttickets={tickets:?}"
                );
                assert_eq!(tickets[1..], [0, 0], "{name}");
                let fresh = STALE_US / TURN_US + 1;
                let stands = backoff_us.map_or(fresh, |backoff_us| fresh.min(backoff_us / TURN_US));
                let sealed = stands.min(phases) as usize;
                let tag = format!("{name} {take:?} {backoff_us:?} {period_us}");
                match exit_of(last) {
                    Some(ExitStatus::Resumed(_)) => assert_eq!(resumed, phases as usize, "{tag}"),
                    Some(_) if take == Take::Changes => {
                        assert!(handled + refused + tickets[0] >= sealed)
                    }
                    Some(ExitStatus::Restarting(Restart::TransferRefused)) => {
                        assert_eq!([handled, refused, tickets[0]], [0, sealed, sealed], "{tag}");
                    }
                    Some(ExitStatus::Restarting(_)) => {
                        assert_eq!([handled, refused, tickets[0]], [0, 0, sealed], "{tag}");
                    }
                    Some(_) => assert_eq!([handled, refused, tickets[0]], [sealed, 0, 0], "{tag}"),
                    None => panic!("{tag}: the last status holds no exit"),
                }
            }
        }
    }
}

const LABELS: [ExitStatus; 15] = [
    ExitStatus::Received,
    ExitStatus::Draining,
    ExitStatus::Withdrawn,
    ExitStatus::Waiting,
    ExitStatus::Exited,
    ExitStatus::Resumed(Resume::Deadline),
    ExitStatus::Resumed(Resume::Cut),
    ExitStatus::Resumed(Resume::Standby),
    ExitStatus::Resumed(Resume::Store),
    ExitStatus::Restarting(Restart::Deadline),
    ExitStatus::Restarting(Restart::Refused(Stale::Target)),
    ExitStatus::Restarting(Restart::Refused(Stale::Volume)),
    ExitStatus::Restarting(Restart::Planned),
    ExitStatus::Restarting(Restart::TransferRefused),
    ExitStatus::Restarting(Restart::TransferUnknown),
];

#[test]
fn each_exit_label_meets_the_rows_that_name_it() {
    let ran = tenure(&ends().remove(0));
    let base = (ran.statuses.last())
        .and_then(|status| status.entry)
        .expect("the ending status holds an entry");
    let exit = base.exit.expect("the ending entry holds the exit");
    let mut counts = [0_usize; 2];
    for status in LABELS {
        let entry = VolumeEntry {
            exit: Some(crate::failover::report::Exit { status, ..exit }),
            ..base
        };
        let held = vec![entry; 91];
        let restarting = fired_on_entries("exit-restarting", &held);
        let stuck = fired_on_entries("exit-stuck", &held);
        counts[0] += usize::from(restarting > 0);
        counts[1] += usize::from(stuck > 0);
        println!(
            "LABEL\t{}\texit-restarting={restarting}\texit-stuck={stuck}",
            label(entry)
        );
    }
    assert_eq!(counts, [6, 2]);
}

fn self_targeted_second(record: &ShardRecord) -> Vec<u8> {
    sealed(
        record,
        Kind::Transfer {
            target: record.owner,
        },
        2,
    )
}

#[test]
fn a_self_targeted_transfer_binds_as_the_ledger_binds_every_operation() {
    let _ = bindings();
    let mut sent = false;
    let over_a_drain = requested_with(
        (warm(), transfer_request, at_open),
        Answer::Commit,
        Built::BOTH,
        long(),
        |_| {},
        |slot| {
            let duties = slot.as_mut().unwrap();
            if !sent && duties.planned_state().is_some() {
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&self_targeted_second(&record));
                sent = true;
            }
        },
    );
    assert!(sent, "the drain ran a turn");
    assert_eq!(bindings(), [Binding::Accept, Binding::Busy]);
    assert_eq!(over_a_drain.exit, Exit::Stopped);
    assert_eq!(over_a_drain.status, Some(ExitStatus::Exited));
    assert_eq!(over_a_drain.record.owner, c_host());

    let mut sent = false;
    let ahead_of_a_late_copy = requested_with(
        (warm(), self_targeted_second, at_open),
        Answer::Commit,
        Built::BOTH,
        long(),
        |_| {},
        |slot| {
            let resumed = super::super::roll_tests::resumed_reason().is_some();
            let duties = slot.as_mut().unwrap();
            if !sent && resumed {
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&transfer_request(&record));
                sent = true;
            }
        },
    );
    assert!(sent, "the self-targeted request resumed");
    assert_eq!(bindings(), [Binding::Accept, Binding::LowSequence]);
    assert_eq!(ahead_of_a_late_copy.exit, Exit::Stopped);
    assert_eq!(
        ahead_of_a_late_copy.status,
        Some(ExitStatus::Resumed(Resume::Standby))
    );
    assert!(!ahead_of_a_late_copy.drained);
    println!(
        "SELF\tover-a-drain\towner={}\tE={}\tahead-of-a-late-copy\towner={}\tE={}",
        over_a_drain.record.owner.get(),
        over_a_drain.record.attempts,
        ahead_of_a_late_copy.record.owner.get(),
        ahead_of_a_late_copy.record.attempts,
    );
}

#[test]
fn a_transfer_and_a_takeover_by_the_named_standby_write_the_same_record() {
    let read = record_of(&warm().0);
    let standby = read.standby.expect("the warm record names a standby");
    let own = crate::failover::retire::Target::of(&read);
    let transferred = crate::failover::flip::transferred(&read, (read.shard, own), standby);
    let taken = crate::failover::flip::taken_over(&read, own, standby);
    assert_eq!(transferred.as_ref().map(|record| record.owner), Ok(standby));
    assert_eq!(transferred, taken);
}
