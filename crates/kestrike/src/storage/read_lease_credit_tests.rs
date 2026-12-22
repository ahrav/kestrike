//! The oracle's rule "a released checkpoint kept capacity its obligations no longer justify", for a lease's
//! credit. A lookup's lease reserves one lease credit (`lease_report().reserved`). `Volume::read(lease, ..)`
//! ends the lease into the read, which keeps the lease's right over the extent and returns the credit, so a
//! storage whose reads ended, whose object was invalidated and whose slots drained holds no credit.
//!
//! The test publishes one object through the device fixture, looks it up, begins `Volume::read` with the
//! lease itself, drives the read to its `Done` and delivers its bytes, then invalidates the object, persists the
//! journal, drops the registration and drains. The rows are built from what production answered: the publication,
//! the hit with its credit and its right over the extent (`Watch::lookup`), the read's command and response
//! buffer from the command table and the pool, the delivery, the right's end at the read's terminal, the
//! retirement and the reclamation (certification and slot service, then fill service). The credit's return is
//! recorded at the first step after which production's lease ledger reads zero, and never when it does not, so a
//! credit production keeps stays held in the recorded history. The pool, slot, extent, credit and command reports
//! follow every step, and a `Checkpoint::Released` follows the drain.
//!
//! The judgment is the oracle's verdict over those rows, Custody and Resources. The test also keeps the
//! lease ledger's reading after each step and the storage's finalization. The sibling runs the same steps and
//! drops the lease without reading; it is judged the same way.

use super::attempt_tests::service;
use super::evict_tests::drain;
use super::finalize::{Finalization, FinalizeError};
use super::oracle_custody_tests::{META, Watch, buffer, command, generated, in_use, lengths};
use super::owner_fixture::{Device, arena, invalidate, publish, storage};
use super::publish_tests::key;
use super::test_platform::{TestPlatform, finalize};
use super::volume::ReadStatus;
use super::volume_fixture::{TestVolume, drive};
use super::{BufferArena, Storage};
use crate::oracle::{
    Checkpoint, Custodian, KeyId, Label, Obligation, Outcome, ResourceKind, Verdict, check,
};

const OWNER: (KeyId, Label) = (KeyId(0), Label(1));
/// The row instance of the first credit a `Watch` records, the one lease of this test.
const CREDIT: (ResourceKind, u32, u64) = (ResourceKind::Credit, 0, 0);

/// The steps after which the test reads the ledgers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Published,
    Leased,
    /// `Volume::read` admitted the lease; its command is outstanding.
    Begun,
    /// The read's `Done` was delivered, or the sibling dropped its lease.
    Ended,
    Invalidated,
    Unregistered,
    Drained,
}

/// What the test saw beside its rows.
struct Seen {
    /// `lease_report().reserved` after each step.
    reserved: Vec<(Step, Option<usize>)>,
    /// Whether the recorded history still holds the lease's credit.
    credit_held: bool,
    /// The first step after which the lease ledger read zero with the credit held.
    returned_after: Option<Step>,
}

struct Run {
    verdict: Verdict,
    seen: Seen,
    /// The read's status and whether its bytes were the published payload; `None` for the sibling.
    read: Option<(ReadStatus, bool)>,
    finalization: Result<Finalization, FinalizeError>,
}

/// Reads the lease ledger after `step`, records the credit's return when the ledger shows it, and records
/// the pool, ledger and table reports.
fn observe(
    w: &mut Watch,
    seen: &mut Seen,
    step: Step,
    storage: &Storage<TestPlatform>,
    arena: &BufferArena<TestPlatform>,
    volume: &TestVolume<'_, '_>,
) {
    let reserved = storage.lease_report().map(|report| report.reserved);
    if seen.credit_held && reserved == Some(0) {
        w.rec.release(CREDIT, Custodian::Reader);
        seen.credit_held = false;
        seen.returned_after = Some(step);
    }
    seen.reserved.push((step, reserved));
    w.reports(storage, arena, volume);
}

/// Publishes one object, takes a lease on it, reads it through the volume with that lease when `read` and
/// drops the lease when not, then invalidates, unregisters, drains and finalizes.
fn run(read: bool) -> Run {
    let mut storage = storage(8);
    let arena = arena(4);
    let (verdict, seen, outcome) = {
        let storage = &storage;
        let mut device = Device::new(storage, &arena);
        let mut w = Watch::in_episode(storage, 1);
        let mut seen = Seen {
            reserved: Vec::new(),
            credit_held: false,
            returned_after: None,
        };
        let object = key(1);
        let payload = generated(OWNER.0, OWNER.1, 3000);
        publish(storage, &mut device, &object, META, &payload);
        let at = w.published((storage, &device), &object, OWNER, &payload);
        observe(
            &mut w,
            &mut seen,
            Step::Published,
            storage,
            &arena,
            &device.volume,
        );

        let mut reader = storage.register().expect("a registration");
        let (lease, hit) = w
            .lookup(storage, &mut reader, &object, OWNER)
            .expect("the object");
        seen.credit_held = true;
        observe(
            &mut w,
            &mut seen,
            Step::Leased,
            storage,
            &arena,
            &device.volume,
        );

        let outcome = if read {
            let before = in_use(&arena);
            let op = device.volume.read(lease, u64::MAX).expect("admitted");
            let pending: Vec<_> = device
                .volume
                .table_tokens()
                .into_iter()
                .filter_map(|(token, pending)| pending.then_some(token))
                .collect();
            assert_eq!(pending.len(), 1, "premise: one outstanding command");
            let fresh: Vec<_> = in_use(&arena).difference(&before).copied().collect();
            assert_eq!(fresh.len(), 1, "premise: one response buffer");
            let (token, response) = (command(pending[0]), buffer(fresh[0]));
            w.rec.take(token, Custodian::Storage, None);
            w.rec.take(response, Custodian::Storage, None);
            observe(
                &mut w,
                &mut seen,
                Step::Begun,
                storage,
                &arena,
                &device.volume,
            );

            let delivered = drive(&mut device.volume, &device.control, op);
            let status = delivered.status;
            let intact = delivered.bytes == payload;
            if let Some(info) = delivered.info {
                w.rec.delivered(
                    hit,
                    OWNER,
                    lengths(payload.len()),
                    (info.identity().session, info.identity().allocation),
                    Outcome::Complete,
                    delivered.bytes,
                );
            }
            w.rec.terminal(token, Outcome::Complete);
            w.rec.release(response, Custodian::Storage);
            // The read held the lease's right over the extent until its last command's terminal.
            w.duplicate_returned(at);
            Some((status, intact))
        } else {
            drop(lease);
            w.duplicate_returned(at);
            None
        };
        observe(
            &mut w,
            &mut seen,
            Step::Ended,
            storage,
            &arena,
            &device.volume,
        );

        invalidate(storage, &object).expect("invalidated");
        w.rec.invalidate(OWNER.0, Outcome::Acknowledged);
        w.retired(at);
        device.persist_journal();
        observe(
            &mut w,
            &mut seen,
            Step::Invalidated,
            storage,
            &arena,
            &device.volume,
        );

        drop(reader);
        observe(
            &mut w,
            &mut seen,
            Step::Unregistered,
            storage,
            &arena,
            &device.volume,
        );

        drain(storage);
        w.reclaimed(at, OWNER);
        // The publisher's fill record departed with its publication; fill service frees it.
        service(storage);
        observe(
            &mut w,
            &mut seen,
            Step::Drained,
            storage,
            &arena,
            &device.volume,
        );
        w.rec.checkpoint(Checkpoint::Released);
        (check(&w.rec.finish()), seen, outcome)
    };
    Run {
        verdict,
        seen,
        read: outcome,
        finalization: finalize(&mut storage),
    }
}

#[unit_fixture]
fn reserved_after(run: &Run, step: Step) -> Option<usize> {
    run.seen
        .reserved
        .iter()
        .find(|&&(at, _)| at == step)
        .and_then(|&(_, reserved)| reserved)
}

#[unit_fixture]
/// The oracle passes Custody and Resources over the rows of `run`.
fn judge(run: &Run) {
    assert_eq!(
        run.verdict.violated(),
        None,
        "the oracle judges the recorded history; the lease ledger read {:?}",
        run.seen.reserved
    );
    assert!(
        run.verdict
            .satisfies(&[Obligation::Custody, Obligation::Resources]),
        "the oracle passes Custody and Resources: {:?}",
        run.verdict
    );
}

/// A read that takes the lookup's lease returns the lease's credit at its admission: the released
/// checkpoint after the drain holds no credit, and the storage finalizes `Drained`.
#[test]
fn a_volume_read_of_a_lease_returns_the_credit_before_the_released_checkpoint() {
    let run = run(true);
    assert_eq!(
        (
            reserved_after(&run, Step::Published),
            reserved_after(&run, Step::Leased)
        ),
        (Some(0), Some(1)),
        "premise: the lookup's lease reserved the one credit"
    );
    assert_eq!(
        run.read,
        Some((ReadStatus::Complete, true)),
        "premise: the read completed with the published bytes"
    );
    judge(&run);
    assert_eq!(
        run.seen.returned_after,
        Some(Step::Begun),
        "the lease ledger read zero once the read took the lease: {:?}",
        run.seen.reserved
    );
    for step in [
        Step::Begun,
        Step::Ended,
        Step::Invalidated,
        Step::Unregistered,
        Step::Drained,
    ] {
        assert_eq!(
            reserved_after(&run, step),
            Some(0),
            "no credit is reserved after {step:?}"
        );
    }
    assert_eq!(
        run.finalization,
        Ok(Finalization::Drained),
        "the storage finalizes with nothing held"
    );
}

/// The sibling: the same steps with the lease dropped and no read. The drop returns the credit and the
/// oracle passes the same way.
#[test]
fn a_dropped_lease_returns_the_credit_before_the_released_checkpoint() {
    let run = run(false);
    assert_eq!(
        (
            reserved_after(&run, Step::Published),
            reserved_after(&run, Step::Leased)
        ),
        (Some(0), Some(1)),
        "premise: the lookup's lease reserved the one credit"
    );
    assert_eq!(run.read, None, "premise: the sibling reads nothing");
    judge(&run);
    assert_eq!(
        run.seen.returned_after,
        Some(Step::Ended),
        "the lease ledger read zero once the lease was dropped: {:?}",
        run.seen.reserved
    );
    for step in [
        Step::Ended,
        Step::Invalidated,
        Step::Unregistered,
        Step::Drained,
    ] {
        assert_eq!(
            reserved_after(&run, step),
            Some(0),
            "no credit is reserved after {step:?}"
        );
    }
    assert_eq!(
        run.finalization,
        Ok(Finalization::Drained),
        "the storage finalizes with nothing held"
    );
}
