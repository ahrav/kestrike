//! A funded maintenance interval on a full volume, judged by the oracle's Progress rule.
//!
//! The oracle's Progress rule "a qualified funded interval produced no exact hit":
//! once the holders have returned, funded maintenance restores room for a largest record within its
//! action bound, and a fresh publication then serves an exact hit.
//!
//! The scenario fills an attached simulated volume with residents that nothing invalidated: largest
//! records first and then, under leases on the first four residents, one-unit records until a
//! one-unit fill of a new key is refused for the clean reserve. The holders then return, so room can
//! come only from the eviction of live residents. The scenario stops its funded calls at the bound
//! and attempts the fresh publication either way, so a storage that never recovers ends in a missed
//! lookup after a qualified checkpoint, and the oracle refuses the interval under the rule above.

use super::budget::WorkBudget;
use super::churn_tests::{BODY_CAP, Geometry, METADATA_CAP, churn_storage};
use super::lookup::LookupError;
use super::lookup_tests::lookup;
use super::publish_tests::{TRIES, budget, key};
use super::test_platform::TestPlatform;
use super::volume::ReadStatus;
use super::volume_fixture::{Device, arena_with, read_back, settle};
use super::writable_tests::reserve;
use super::{FillReserveError, Storage};
use crate::index::{Key, ShardIndex};
use crate::oracle::{
    ActionKind, Checkpoint, Custodian, KeyId, Label, Obligation, Outcome, Recorder, ReportKind,
    ReportState, ResourceKind, Row, Verdict, check,
};

/// The volume and storage shape: 64 units, sixteen slots, 8 KiB chunks and a clean reserve of two
/// units. `churn_storage` sets the headroom watermarks from it.
const GEOMETRY: Geometry = Geometry::ORIGINAL;
/// Metadata and body bytes of the largest record the storage admits.
const LARGEST: (usize, usize) = (METADATA_CAP, BODY_CAP);
/// Metadata and body bytes of a one-unit record: the last residents and the fresh publication.
const SMALL: (usize, usize) = (4, 64);
/// Leases the scenario holds on residents while the volume fills.
const HOLDERS: u32 = 4;
const K: KeyId = KeyId(0);
const A: Label = Label(1);
const RULE: &str = "a qualified funded interval produced no exact hit";

#[unit_fixture]
/// The funded action bound, from the geometry: each of at most slot-count victims is committed
/// within slot-count calls, each extent of a victim after its first takes one call more, and two
/// full stage cycles follow the last commit for certification and reclamation.
fn funded_limit() -> u32 {
    GEOMETRY.funded_limit() as u32
}

/// Whether a largest record's units are claimable and a slot is free.
fn room(storage: &Storage<TestPlatform>) -> bool {
    let domain = storage.domain_report().expect("a domain report");
    domain.claimable_units >= GEOMETRY.largest() && domain.free_slots > 0
}

#[unit_fixture]
/// Reserves, writes and publishes `payload` under `object` on one attempt and drops the
/// publisher's lease. Returns the record tag of the allocation, or the reservation's refusal.
fn publish_once<'s>(
    storage: &'s Storage<TestPlatform>,
    device: &mut Device<'s, '_>,
    object: &Key,
    metadata: usize,
    payload: &[u8],
) -> Result<u64, FillReserveError> {
    let mut fill = reserve(storage, object, metadata, payload.len() - metadata)?;
    let tag = fill.id().record_tag();
    device.fill(&mut fill, payload);
    let lease = fill
        .publish(&mut device.volume, u64::MAX, TRIES, &mut budget())
        .expect("a reserved and written fill publishes");
    drop(lease);
    Ok(tag)
}

#[unit_fixture]
/// Publishes records of `sizes` under new keys from `*next` on until a reservation is refused, and
/// returns that refusal. `*next` ends one past the refused key.
fn fill_until_refused<'s>(
    storage: &'s Storage<TestPlatform>,
    device: &mut Device<'s, '_>,
    next: &mut u8,
    (metadata, body): (usize, usize),
) -> FillReserveError {
    for _ in 0..=GEOMETRY.slots {
        let payload = vec![*next; metadata + body];
        let outcome = publish_once(storage, device, &key(*next), metadata, &payload);
        *next += 1;
        // The fill service returns the attempt's fill record, admitted or refused, so the next
        // key finds one free.
        storage
            .service_fills(ShardIndex(0), TRIES, &mut budget())
            .expect("premise: the fill service ran");
        match outcome {
            Ok(_) => device.persist_journal(),
            Err(refusal) => return refusal,
        }
    }
    panic!("premise: more publications than slots were admitted");
}

/// What one run of the scenario saw and recorded.
struct Interval {
    /// The oracle rows of the judged interval.
    rows: Vec<Row>,
    /// The refusal of the last one-unit fill of a new key, before the holders returned.
    refused: FillReserveError,
    /// Residents when that fill was refused.
    residents: usize,
    /// Whether room was already there before the first funded call.
    room_before: bool,
    /// Funded actions taken; never more than `funded_limit()`.
    funded: u32,
    /// Whether room was there when the funded calls stopped.
    room_after: bool,
    /// Victims maintenance evicted over the run.
    evicted: u64,
    /// Whether the fresh publication was admitted on its one attempt.
    published: bool,
}

#[unit_fixture]
fn interval() -> Interval {
    let storage = churn_storage(GEOMETRY, false);
    let arena = arena_with(6, 6);
    let mut device = Device::new(storage, &arena);
    let mut reader = storage.register().expect("a registration");
    let mut rec = Recorder::new(1);
    let mut next = 1u8;

    // Largest records until one is refused, then holders on the first residents, then one-unit
    // records until one is refused: the volume holds only its clean reserve.
    let _ = fill_until_refused(storage, &mut device, &mut next, LARGEST);
    let mut holders = Vec::new();
    for credit in 0..HOLDERS {
        let held = key(1 + credit as u8);
        holders.push(lookup(&mut reader, &held, 4).expect("premise: a resident is held"));
        rec.take((ResourceKind::Credit, credit, 0), Custodian::Reader, None);
    }
    let refused = fill_until_refused(storage, &mut device, &mut next, SMALL);
    let residents = super::owner_fixture::residents(storage);
    let room_before = room(storage);

    // The holders return.
    holders.clear();
    for credit in 0..HOLDERS {
        rec.release((ResourceKind::Credit, credit, 0), Custodian::Reader);
    }
    let credits = storage
        .lease_report()
        .map_or(ReportState::Absent, |report| {
            ReportState::Value(report.reserved as u64)
        });
    rec.report(ResourceKind::Credit, ReportKind::Ledger, credits);
    settle(&mut device.volume, &device.control);
    for (token, pending) in device.volume.table_tokens() {
        if pending {
            let slot = u32::from(super::device::slot_of(token));
            rec.take(
                (ResourceKind::Command, slot, token.raw()),
                Custodian::Storage,
                None,
            );
        }
    }
    let table = device.volume.table_report();
    rec.report(
        ResourceKind::Command,
        ReportKind::Table,
        ReportState::Value(u64::from(table.pending + table.abandoned)),
    );

    // Funded maintenance, stopped at the bound whether or not room came back. A refused call
    // still counts one action.
    let limit = funded_limit();
    let mut funded = 0;
    while !room(storage) && funded < limit {
        settle(&mut device.volume, &device.control);
        let _ = storage.maintain(&mut WorkBudget::new(1 << 16));
        let _ = storage.service_fills(ShardIndex(0), TRIES, &mut budget());
        funded += 1;
    }
    let room_after = room(storage);
    let evicted = storage.maintain_totals().evicted;
    rec.checkpoint(Checkpoint::Qualified { funded, limit });

    // The fresh publication, one attempt, judged on the write evidence of its own window.
    let fresh = key(next);
    let content = Recorder::content(K, A, SMALL.0 as u32, SMALL.1 as u64);
    device.volume.clear_bound();
    device.control.clear_capture();
    let published = publish_once(storage, &mut device, &fresh, SMALL.0, &content).ok();
    if let Some(tag) = published {
        let written = crate::net::fills_written_in(device.volume.bound_tokens(), &device.control)
            .pop()
            .expect("the fresh fill's write evidence");
        rec.published_written(
            K,
            A,
            SMALL.0 as u32,
            &content,
            (device.volume.session(), tag),
            Some(written),
        );
    }
    match lookup(&mut reader, &fresh, 4) {
        Ok(lease) => {
            let read = rec.lookup(K, Outcome::Hit, Some(A));
            let delivered = read_back(&mut device.volume, &device.control, &lease);
            if delivered.status == ReadStatus::Complete
                && let Some(info) = delivered.info
            {
                rec.delivered(
                    read,
                    (K, A),
                    (SMALL.0 as u32, SMALL.1 as u64),
                    (info.identity().session, info.identity().allocation),
                    Outcome::Complete,
                    delivered.bytes,
                );
            }
        }
        Err(LookupError::Missing) => {
            rec.lookup(K, Outcome::Missing, None);
        }
        Err(other) => panic!("the fresh key's lookup answered {other:?}"),
    }
    rec.checkpoint(Checkpoint::Stopped);
    Interval {
        rows: rec.rows().to_vec(),
        refused,
        residents,
        room_before,
        funded,
        room_after,
        evicted,
        published: published.is_some(),
    }
}

#[unit_fixture]
/// The premises both tests stand on: the volume was full of residents and short of room before
/// the holders returned, and the funded calls stayed within the bound.
fn premises(run: &Interval) {
    assert!(
        matches!(run.refused, FillReserveError::CleanReserve),
        "premise: the last one-unit fill was refused with {:?}, not for the clean reserve",
        run.refused
    );
    assert!(
        run.residents > HOLDERS as usize,
        "premise: {} residents filled the volume",
        run.residents
    );
    assert!(
        !run.room_before,
        "premise: the full volume had room before any funded call"
    );
    assert!(
        run.funded <= funded_limit(),
        "premise: the scenario counted {} funded actions past its bound",
        run.funded
    );
}

#[unit_fixture]
/// The operation of the fresh key's lookup, the last lookup of the rows.
fn fresh_lookup(rows: &[Row]) -> crate::oracle::OpId {
    rows.iter()
        .rfind(|row| row.kind == ActionKind::Lookup)
        .expect("the fresh key's lookup")
        .op
}

#[test]
fn funded_maintenance_after_the_holders_return_serves_an_exact_hit() {
    let run = interval();
    premises(&run);
    // The qualified funded interval must hold an exact hit of a publication made after
    // the checkpoint, and the hit's bytes must be the publication's.
    let verdict = check(&Recorder::rebuilt(run.rows.clone()));
    assert!(
        verdict.satisfies(&[Obligation::Progress, Obligation::Bytes]),
        "the oracle refused the funded interval ({} funded actions of {}): {verdict:?}",
        run.funded,
        funded_limit()
    );
    // The room came from funded maintenance evicting live residents, and the fresh publication
    // was admitted on its first attempt.
    assert!(run.funded > 0, "no funded action ran");
    assert!(
        run.room_after,
        "funded maintenance left no room within its bound"
    );
    assert!(run.evicted > 0, "maintenance evicted no resident");
    assert!(
        run.published,
        "the fresh publication was refused on its first attempt"
    );
}

#[test]
fn the_same_interval_with_a_missed_lookup_fails_the_named_rule() {
    let run = interval();
    premises(&run);
    let attempt = fresh_lookup(&run.rows);
    // The interval with its hit taken out: the fresh key's lookup misses and nothing is delivered,
    // while the fresh publication's rows stay. A miss beside a publication is legal history; the
    // funded interval's Progress judgment rejects it.
    let missed = run
        .rows
        .into_iter()
        .filter(|row| !(row.op == attempt && row.kind != ActionKind::Lookup))
        .map(|mut row| {
            if row.op == attempt {
                row.outcome = Some(Outcome::Missing);
                row.label = None;
                row.clock = None;
            }
            row
        });
    let Verdict::Violation(violation) = check(&Recorder::rebuilt(missed)) else {
        panic!("the oracle accepted a funded interval whose lookup missed");
    };
    assert_eq!(
        (violation.obligation, violation.rule, violation.op),
        (Obligation::Progress, RULE, attempt)
    );
}
