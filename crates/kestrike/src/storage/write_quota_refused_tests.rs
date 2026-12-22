//! The write quota of a fill around a submit the device refuses.
//!
//! A custody rule of the oracle (`oracle/custody.rs`): "a write quota was taken without
//! its command". The write quota of a fill is the production count `WriteProgress::outstanding_units`
//! . `Volume::write_at` charges a command's units to its write set before the driver
//! call, so a submit the device refuses must give the units back: a unit the set still counts after the
//! refusal is a quota no command holds.
//!
//! Every history attaches a volume over the simulated disk, reserves one fill and receives its object in
//! several calls. It reads the fill four times: before the refusal, after the call whose submit the device
//! refuses, after the calls that submit the staged segment again, and once the volume applied every
//! terminal. Each reading takes three counts from three places: the write commands the device accepted and
//! has not completed, with their units, from the device's capture; the table's pending count from
//! `Volume::table_report`; and the set's `outstanding_commands` and `outstanding_units` from
//! `WritableFill::progress`.
//!
//! The history writes each reading as oracle custody rows, since no recorder of the crate writes a
//! write-quota row from production state. A command the device holds is a Command take and a WriteQuota take
//! of its units under the command's index and token; a command that completed is a terminal and the quota's
//! release. Units the set counts beyond those of the held commands are a WriteQuota take under an index and
//! token no command holds. A WriteProgress report carries the set's `outstanding_units`. `oracle::check`
//! judges the rows.
//!
//! The rows come from the readings alone, so the verdict is not a second witness of production. The oracle
//! refuses them when a reading's `outstanding_units` differs from the units of the commands the device
//! holds: more units are a quota take with no command, and fewer make the write-progress report disagree
//! with the rows' total. The per-reading assertion compares the same counts directly and also checks
//! `outstanding_commands`, which no row carries.
//!
//! - Fault, `a_refused_submit_leaves_no_quota_without_a_command` (two cases): `SimControl::refuse_next`
//!   with a queue-full refusal before the second call, and `VolumeReport::writes_refused` shows it. In the
//!   first case the refused submit is the set's only one, so the set must count nothing; in the second a
//!   command of four units is pending when the next submit is refused, so the set must count those four
//!   units. After the later accepted submits the set counts the units of the pending commands, and after the
//!   terminals it counts none and every unit is complete.
//! - Counterpart, `accepted_submits_take_each_quota_with_its_command`: the same two fills with no refusal.
//!
//! Each history reads into plain values, lets the fill, the volume, the buffers and the storage go, and
//! asserts afterwards, premises first.

use super::device::sim::Captured;
use super::device::{IO_UNIT, Operation, RefusalReason, SubmitRefusal};
use super::publish_tests::key;
use super::volume_fixture::{BUFFER, Device, ample_io, arena_with, settle};
use super::writable_tests::{bytes, reserve, wide};
use crate::oracle::{
    Custodian, Obligation, Outcome, Recorder, ReportKind, ReportState, ResourceKind, Verdict, check,
};

/// Units of one full write buffer.
const BUFFER_UNITS: u64 = BUFFER as u64 / IO_UNIT as u64;
/// Calls of `receive` the staged segment and the rest of the object get to be submitted in.
const RETRIES: usize = 4;

/// One fill: the object's length, the bytes its first call receives, and whether the device refuses the
/// next write submit after that call.
#[derive(Debug, Clone, Copy)]
struct Case {
    len: usize,
    cut: usize,
    refuse: bool,
    /// Write commands pending when the second call returns in the refused history.
    pending_at_refusal: usize,
}

/// The refused submit is the fill's only one: the first call stages half a buffer and submits nothing.
const ONLY: Case = Case {
    len: 2 * BUFFER as usize,
    cut: BUFFER as usize / 2,
    refuse: true,
    pending_at_refusal: 0,
};

/// A command is pending at the refusal: the first call fills two buffers and submits the second.
const PENDING: Case = Case {
    len: 2 * BUFFER as usize + 1000,
    cut: 2 * BUFFER as usize,
    refuse: true,
    pending_at_refusal: 1,
};

/// One reading of the fill.
#[derive(Debug, Clone)]
struct Reading {
    /// Bytes the fill has received.
    received: u64,
    /// The volume's count of refused write submits.
    writes_refused: u64,
    /// Write commands the device accepted for this fill and has not completed: `(index, token, units)`,
    /// from the device's capture.
    pending: Vec<(u32, u64, u64)>,
    /// Commands the table holds pending, beyond those it held before the fill.
    table_pending: u64,
    /// The set's progress.
    outstanding_commands: u64,
    outstanding_units: u64,
    submitted_units: u64,
    completed_units: u64,
    len_units: u64,
    failed: bool,
}

impl Reading {
    /// Units of the commands the device holds pending for the fill.
    fn pending_units(&self) -> u64 {
        self.pending.iter().map(|&(_, _, units)| units).sum()
    }
}

/// What one history showed.
#[derive(Debug)]
struct Seen {
    case: Case,
    /// What the first call, the second call and the later calls returned.
    first: Result<usize, String>,
    second: Result<usize, String>,
    later: Vec<Result<usize, String>>,
    /// The readings after the first call, after the second, after the later calls, and after the terminals.
    before: Reading,
    refused: Reading,
    resubmitted: Reading,
    settled: Reading,
    /// The oracle's verdict on the custody rows the readings wrote.
    verdict: Verdict,
}

/// The custody rows of one history and the quotas they hold.
struct Rows {
    recorder: Recorder,
    /// Quotas recorded as held with their commands: `(index, token)`.
    held: Vec<(u32, u64)>,
    /// Units recorded as taken under no command.
    unaccounted: u64,
}

impl Rows {
    /// Writes one reading: terminals and quota releases of the commands that completed, command and quota
    /// takes of the commands accepted since, a quota take under no command for units the set counts beyond
    /// those, and the set's count as the write-progress report.
    fn record(&mut self, reading: &Reading) {
        let rows = &mut self.recorder;
        self.held.retain(|&(index, token)| {
            let pending = reading
                .pending
                .iter()
                .any(|&(i, t, _)| (i, t) == (index, token));
            if !pending {
                rows.terminal((ResourceKind::Command, index, token), Outcome::Complete);
                rows.release((ResourceKind::WriteQuota, index, token), Custodian::Storage);
            }
            pending
        });
        for &(index, token, units) in &reading.pending {
            if !self.held.contains(&(index, token)) {
                rows.take(
                    (ResourceKind::Command, index, token),
                    Custodian::Storage,
                    None,
                );
                rows.take(
                    (ResourceKind::WriteQuota, index, token),
                    Custodian::Storage,
                    Some((0, units)),
                );
                self.held.push((index, token));
            }
        }
        let unaccounted = reading
            .outstanding_units
            .saturating_sub(reading.pending_units());
        if unaccounted > self.unaccounted {
            // No command of the table holds these units: the index is past every command of the fill and
            // the token is none the device issued for it.
            rows.take(
                (ResourceKind::WriteQuota, u32::MAX, 0),
                Custodian::Storage,
                Some((0, unaccounted - self.unaccounted)),
            );
            self.unaccounted = unaccounted;
        }
        rows.report(
            ResourceKind::WriteQuota,
            ReportKind::WriteProgress,
            ReportState::Value(reading.outstanding_units),
        );
    }
}

fn queue_full() -> SubmitRefusal {
    SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    }
}

/// Runs one fill: the first call receives `cut` bytes, the device refuses the next write submit when the
/// case says so, the second call receives the rest, further calls run until every unit is submitted, and
/// the volume applies every terminal.
fn history(case: Case, n: u8) -> Seen {
    let storage = wide(8, 8);
    let buffers = arena_with(4, 9);
    let payload = bytes(case.len, 5);
    let seen = {
        let mut dev = Device::new(&storage, &buffers);
        let mut fill = reserve(&storage, &key(n), 0, case.len).unwrap();
        let events = dev.control.capture().events.len();
        let table = dev.volume.table_report().pending;
        let read = |fill: &super::WritableFill<'_, '_, _>, dev: &Device<'_, '_>| {
            let capture = dev.control.capture();
            let events = &capture.events[events..];
            let delivered = |token| {
                events.iter().any(
                    |event| matches!(*event, Captured::Delivered { token: t, .. } if t == token),
                )
            };
            let pending = events
                .iter()
                .filter_map(|event| match *event {
                    Captured::Submitted {
                        token,
                        operation: Operation::Write,
                        device,
                        ..
                    } => Some((token, u64::from(device.byte_len()) / IO_UNIT as u64)),
                    _ => None,
                })
                .enumerate()
                .filter(|&(_, (token, _))| !delivered(token))
                .map(|(index, (token, units))| (index as u32, token.raw(), units))
                .collect();
            let progress = fill.progress(&dev.volume);
            Reading {
                received: fill.received(),
                writes_refused: dev.volume.report().writes_refused,
                pending,
                table_pending: u64::from(dev.volume.table_report().pending - table),
                outstanding_commands: u64::from(progress.outstanding_commands),
                outstanding_units: u64::from(progress.outstanding_units),
                submitted_units: u64::from(progress.submitted_units),
                completed_units: u64::from(progress.completed_units),
                len_units: u64::from(progress.len_units),
                failed: progress.failed,
            }
        };
        let mut rows = Rows {
            recorder: Recorder::new(1),
            held: Vec::new(),
            unaccounted: 0,
        };
        let words = |result: Result<usize, super::ReceiveError>| {
            result.map_err(|error| format!("{error:?}"))
        };

        let first = words(fill.receive(&mut dev.volume, &payload[..case.cut], &mut ample_io()));
        let before = read(&fill, &dev);
        rows.record(&before);

        if case.refuse {
            dev.control.refuse_next(queue_full());
        }
        let at = fill.received() as usize;
        let second = words(fill.receive(&mut dev.volume, &payload[at..], &mut ample_io()));
        let refused = read(&fill, &dev);
        rows.record(&refused);

        let mut later = Vec::new();
        for _ in 0..RETRIES {
            let progress = fill.progress(&dev.volume);
            if progress.submitted_units == progress.len_units {
                break;
            }
            let at = fill.received() as usize;
            later.push(words(fill.receive(
                &mut dev.volume,
                &payload[at..],
                &mut ample_io(),
            )));
        }
        let resubmitted = read(&fill, &dev);
        rows.record(&resubmitted);

        settle(&mut dev.volume, &dev.control);
        let settled = read(&fill, &dev);
        rows.record(&settled);
        drop(fill);
        Seen {
            case,
            first,
            second,
            later,
            before,
            refused,
            resubmitted,
            settled,
            verdict: check(&rows.recorder.finish()),
        }
    };
    drop(buffers);
    drop(storage);
    seen
}

#[unit_fixture]
/// The premises every history shares: the first call took its bytes, the table's pending count is the
/// capture's at every reading, the whole object was received and submitted, and every command reached a
/// written terminal.
fn premises(seen: &Seen) {
    assert_eq!(
        seen.first,
        Ok(seen.case.cut),
        "premise not formed: the first call received its bytes; {seen:?}"
    );
    for reading in [
        &seen.before,
        &seen.refused,
        &seen.resubmitted,
        &seen.settled,
    ] {
        assert_eq!(
            reading.table_pending,
            reading.pending.len() as u64,
            "premise not formed: the table holds pending the commands the device's capture shows; {seen:?}"
        );
    }
    assert_eq!(
        (seen.resubmitted.received, seen.resubmitted.submitted_units),
        (seen.case.len as u64, seen.resubmitted.len_units),
        "premise not formed: the later calls received and submitted the whole object; {seen:?}"
    );
    assert!(
        !seen.resubmitted.pending.is_empty(),
        "premise not formed: commands are pending after the accepted submits; {seen:?}"
    );
    assert_eq!(
        (
            seen.settled.pending.len(),
            seen.settled.outstanding_commands,
            seen.settled.completed_units,
            seen.settled.failed
        ),
        (0, 0, seen.settled.len_units, false),
        "premise not formed: every command reached a written terminal; {seen:?}"
    );
}

#[unit_fixture]
/// The judgment every history shares: at every reading the set counts the units of the commands the table
/// holds pending for it, no more and no fewer. The oracle's verdict over the rows restates that comparison as
/// its custody rule and is asserted first, so a failure names the rule.
fn every_quota_has_its_command(seen: &Seen) {
    assert_eq!(
        seen.verdict.violated(),
        None,
        "the oracle refused the custody rows of the fill; {seen:?}"
    );
    assert!(
        seen.verdict.satisfies(&[Obligation::Custody]),
        "the oracle judged custody over the recorded rows; {seen:?}"
    );
    for (stage, reading) in [
        ("after the first call", &seen.before),
        ("after the second call", &seen.refused),
        ("after the later calls", &seen.resubmitted),
        ("after the terminals", &seen.settled),
    ] {
        assert_eq!(
            (reading.outstanding_commands, reading.outstanding_units),
            (reading.pending.len() as u64, reading.pending_units()),
            "{stage} the set counts the commands the table holds pending and their units; {seen:?}"
        );
    }
    assert_eq!(
        seen.settled.outstanding_units, 0,
        "after the terminals the set counts no unit; {seen:?}"
    );
}

/// A write submit the device refuses leaves no unit charged to its write set: none when the refused submit
/// is the set's only one, and only the pending command's units otherwise.
#[test]
fn a_refused_submit_leaves_no_quota_without_a_command() {
    let histories = [history(ONLY, 1), history(PENDING, 2)];
    for seen in &histories {
        premises(seen);
        assert_eq!(
            (seen.before.writes_refused, seen.refused.writes_refused),
            (0, 1),
            "premise not formed: the device refused one write submit in the second call; {seen:?}"
        );
        assert!(
            seen.refused.submitted_units < seen.refused.len_units && !seen.later.is_empty(),
            "premise not formed: the refused segment stayed staged for a later call; {seen:?}"
        );
        assert_eq!(
            seen.refused.pending.len(),
            seen.case.pending_at_refusal,
            "premise not formed: the commands pending at the refusal; {seen:?}"
        );
        assert_eq!(
            seen.refused.pending_units(),
            seen.case.pending_at_refusal as u64 * BUFFER_UNITS,
            "premise not formed: each command pending at the refusal writes one full buffer; {seen:?}"
        );
        every_quota_has_its_command(seen);
    }
}

/// The same fills with no refusal: every submit is accepted, and each quota is taken with its command and
/// returns with the command's terminal.
#[test]
fn accepted_submits_take_each_quota_with_its_command() {
    let histories = [
        history(
            Case {
                refuse: false,
                ..ONLY
            },
            1,
        ),
        history(
            Case {
                refuse: false,
                ..PENDING
            },
            2,
        ),
    ];
    for seen in &histories {
        premises(seen);
        assert_eq!(
            seen.settled.writes_refused, 0,
            "the device refused no write submit; {seen:?}"
        );
        assert_eq!(
            seen.second,
            Ok(seen.case.len - seen.case.cut),
            "the second call received the rest of the object; {seen:?}"
        );
        every_quota_has_its_command(seen);
    }
}
