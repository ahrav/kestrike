//! An identity a whole REMOVE record of a suffix names is never admitted again by a later recovery.
//!
//! The history oracle states it as the rule "a recovery-safe exclusion was readmitted".
//!
//! Tenure A publishes and captures six objects and its record names that checkpoint. The owner the record
//! names then reserves a suffix of one block through the store and its suffix log seals a whole REMOVE record
//! of one captured entry (`warm_sim::removal_of`, an eviction's removal: the key has no coverage entry). The
//! block lands on A's media, certified or not, and A is lost with its host. The standby C takes the volume
//! over and attaches warm. Each run reads how the warm load ended and what a lookup of each captured key
//! answers at `Live`, and records each object's history as oracle rows: the publication, the durable facts
//! and the admission of the captured entry, the REMOVE record on the media as the recovery-safe exclusion of
//! that key and label under the record's allocation as frozen identity, the restart, an admission for each
//! entry the successor's index holds, and the recovered lookup. The oracle judges each object's history.
//! One more run reserves the same suffix and seals the same block, which never reaches the media: the
//! successor restores and serves the entry and every history passes.
//!
//! Each run decides its observations into a value and lets the volume and storage go before a test asserts.

use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, stored_c, takeover_of,
};
use crate::oracle::{
    DurableFact, Hypothesis, KeyId, Label, Obligation, Outcome, Script, Verdict, check,
};
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::read_back;
use crate::storage::warm_sim::{
    append_suffix, attach_successor, block_unit, object_key, removal_of, shard_store, storage,
    tenure_a_with, tick,
};
use crate::storage::{IO_UNIT, MetadataOutcome, ReadStatus, Readiness, ServingAuthority};

use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;

/// The objects tenure A publishes and captures.
const COUNT: u8 = 6;
/// The object whose captured entry the REMOVE record names.
const REMOVED: u8 = 3;
/// The first LSN of the owner's suffix: the record's cut.
const START: u64 = 0;
/// The body length of every object.
const BODY: u64 = 40;
/// The assumption the recovery rows are judged under: the named checkpoint's rows and payloads, and a suffix
/// block that landed, are durable on the media the successor attaches.
const DURABLE: Hypothesis = Hypothesis("the-named-checkpoint-and-landed-suffix-blocks-are-durable");

/// Object `n`'s bytes: four metadata bytes, then the body.
fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; BODY as usize][..]].concat()
}

/// What became of the block that holds the REMOVE record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    /// On the media, and the store certified the suffix to its end.
    Certified,
    /// On the media under an uncertified suffix.
    Landed,
    /// Sealed by the log and never written to the media.
    Unwritten,
}

/// What one takeover showed.
#[derive(Debug)]
struct Recovered {
    /// Whether the store recorded the owner's suffix.
    reserved: bool,
    /// The blocks the suffix log sealed.
    sealed: usize,
    /// The captured entries, by object.
    captured: Vec<u8>,
    /// How the warm load ended.
    outcome: MetadataOutcome,
    /// Whether the volume reached `Live`.
    live: bool,
    /// The objects whose key a lookup at `Live` found, each with whether its bytes read back exactly.
    served: Vec<(u8, bool)>,
    /// The objects whose lookup at `Live` answered `Missing`.
    missing: Vec<u8>,
    /// Lookups that ended another way.
    other: usize,
    /// The oracle's judgment of each object's history: the rule of a violation, or any other verdict that
    /// activates no restart obligation.
    judged: Vec<(u8, Result<(), String>)>,
}

#[unit_fixture]
/// The oracle's verdict of object `n`'s history. `captured` says the named checkpoint holds its entry,
/// `excluded` is the frozen identity of a REMOVE record of it on the media, and `held` is whether the
/// successor's index holds it, with whether its bytes read back exactly.
fn judge(n: u8, captured: bool, excluded: Option<u64>, held: Option<bool>) -> Result<(), String> {
    let (key, label) = (KeyId(0), Label(u64::from(n)));
    let mut script = Script::new();
    script.publish(key, label, BODY);
    if captured {
        for fact in DurableFact::ALL {
            if fact != DurableFact::RecoveryExclusion {
                script.fact(DURABLE, key, label, fact);
            }
        }
        script.admission(DURABLE, key, label);
    }
    if let Some(frozen) = excluded {
        script.exclusion(DURABLE, key, label, frozen);
    }
    script.restart(DURABLE, key);
    if held.is_some() {
        script.admission(DURABLE, key, label);
    }
    match held {
        Some(true) => script.recovered_lookup(DURABLE, key, Outcome::Hit, Some(label)),
        Some(false) => script.recovered_lookup(
            DURABLE,
            key,
            Outcome::Damaged(crate::oracle::Failure::HeaderMismatch),
            Some(label),
        ),
        None => script.recovered_lookup(DURABLE, key, Outcome::Missing, None),
    }
    match check(&script.finish()) {
        Verdict::Violation(violation) => Err(violation.rule.to_owned()),
        pass if pass.satisfies(&[Obligation::Restart]) => Ok(()),
        other => Err(format!("{other:?}")),
    }
}

#[unit_fixture]
/// Tenure A's capture, the owner's suffix with the REMOVE record of object [`REMOVED`] in the state `block`,
/// host loss, C's takeover and warm attach, a lookup of every captured key at `Live`, and the oracle's
/// judgment of each object's history.
fn recovered(block: Block) -> Recovered {
    let a = tenure_a_with(COUNT, content);
    let records = shard_store(a.named, false);
    let captured: Vec<u8> = (1..=COUNT)
        .filter(|n| a.entries.iter().any(|entry| entry.key == object_key(*n)))
        .collect();
    let removed = a
        .entries
        .iter()
        .find(|entry| entry.key == object_key(REMOVED));
    let (mut reserved, mut sealed, mut frozen) = (false, 0, None);
    if let Some(entry) = removed {
        let removal = [removal_of(entry)];
        let appended = append_suffix(&records, START, &removal, block == Block::Certified);
        reserved = appended.unreserved.is_none();
        sealed = appended.blocks.len();
        if block != Block::Unwritten {
            for (lsn, bytes) in &appended.blocks {
                let at = block_unit(*lsn) as usize * IO_UNIT;
                a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(bytes);
                frozen = Some(entry.allocation);
            }
        }
    }

    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut volume, control, _) = attach_successor(&storage, &buffers, &a.media, authority, own);
    PARK.with(|park| park.set(true));
    for _ in 0..128 {
        if !volume.readiness().initializing() {
            break;
        }
        tick(&mut volume, &control);
    }
    let outcome = volume.metadata_outcome();
    let live = outcome == MetadataOutcome::Open
        && match volume.begin_replay(storage.feed_contract(), 0) {
            Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
            began => began == Ok(Readiness::Live),
        };
    let (mut served, mut missing, mut other) = (Vec::new(), Vec::new(), 0);
    if live {
        let mut reader = storage.register().expect("a registration");
        for n in 1..=COUNT {
            match lookup(&mut reader, &object_key(n), 4) {
                Ok(lease) => {
                    let delivered = read_back(&mut volume, &control, &lease);
                    let exact =
                        delivered.status == ReadStatus::Complete && delivered.bytes == content(n);
                    served.push((n, exact));
                }
                Err(LookupError::Missing) => missing.push(n),
                Err(_) => other += 1,
            }
        }
    }
    PARK.with(|park| park.set(false));
    let judged = (1..=COUNT)
        .map(|n| {
            let held = served
                .iter()
                .find(|(m, _)| *m == n)
                .map(|(_, exact)| *exact);
            let excluded = frozen.filter(|_| n == REMOVED);
            (n, judge(n, captured.contains(&n), excluded, held))
        })
        .collect();
    Recovered {
        reserved,
        sealed,
        captured,
        outcome,
        live,
        served,
        missing,
        other,
        judged,
    }
}

#[unit_fixture]
/// Every object but `left_out`, each read back exactly.
fn all_but(left_out: Option<u8>) -> Vec<(u8, bool)> {
    (1..=COUNT)
        .filter(|n| Some(*n) != left_out)
        .map(|n| (n, true))
        .collect()
}

#[unit_fixture]
/// The premises of a run: the checkpoint captured every object, the store recorded the suffix, the log
/// sealed the one block, the warm load ended open and the volume went live.
fn assert_premises(seen: &Recovered, block: Block) {
    assert_eq!(
        seen.captured,
        (1..=COUNT).collect::<Vec<_>>(),
        "premise, {block:?}: tenure A captured every object"
    );
    assert!(
        seen.reserved && seen.sealed == 1,
        "premise, {block:?}: the owner's suffix holds one sealed REMOVE block: {seen:?}"
    );
    assert!(
        seen.outcome == MetadataOutcome::Open && seen.live,
        "premise, {block:?}: the successor's warm load ends open and the volume goes live: {seen:?}"
    );
}

/// A whole REMOVE record on the media, under a certified suffix or an uncertified one, excludes its identity
/// from the successor's recovery: the key is missing at `Live`, every other captured key serves its exact
/// bytes, and the oracle passes each object's history, the removed one's with its exclusion before the
/// restart and no admission after it.
#[test]
fn a_removal_record_on_the_media_keeps_its_identity_out_of_the_next_recovery() {
    for block in [Block::Certified, Block::Landed] {
        let seen = recovered(block);
        assert_premises(&seen, block);
        let passes: Vec<_> = (1..=COUNT).map(|n| (n, Ok(()))).collect();
        assert_eq!(
            seen.judged, passes,
            "{block:?}: the oracle refuses a history of this recovery"
        );
        assert_eq!(
            (&seen.missing, &seen.served, seen.other),
            (&vec![REMOVED], &all_but(Some(REMOVED)), 0),
            "{block:?}: the successor restored the entry a whole REMOVE record names"
        );
    }
}

/// The same suffix is reserved and its block sealed, but the block never reaches the media. The
/// successor restores the entry, every captured key serves its exact bytes, and the oracle passes every
/// history, the named object's with an admission after the restart and no exclusion.
#[test]
fn a_removal_record_that_never_reached_the_media_leaves_its_entry_restored_and_served() {
    let seen = recovered(Block::Unwritten);
    assert_premises(&seen, Block::Unwritten);
    assert_eq!(
        (&seen.missing, &seen.served, seen.other),
        (&Vec::new(), &all_but(None), 0),
        "{seen:?}"
    );
    let passes: Vec<_> = (1..=COUNT).map(|n| (n, Ok(()))).collect();
    assert_eq!(seen.judged, passes);
}
