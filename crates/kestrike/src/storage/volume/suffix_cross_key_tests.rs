//! The recovered replacement for `OTHER` points to an extent that still holds `OLD`'s payload record.
//! A read through `OTHER`'s recovered index entry must reject `OLD`'s record on identity mismatch and
//! deliver zero bytes. A read expecting `OLD`'s identity is the positive control.

use crate::failover::restart::Restarted;
use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of,
};
use crate::storage::lookup_tests::lookup;
use crate::storage::record::HeaderMismatch;
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::read_back;
use crate::storage::warm_sim::{
    append_suffix_to, attach_successor, object_key, shard_store, storage, tenure_replacing, tick,
};
use crate::storage::{MetadataOutcome, ReadStatus, Readiness, ServingAuthority};

use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;
use super::warm_sim::predecessor_session;

const COUNT: u8 = 4;
const OLD: u8 = 2;
const OTHER: u8 = 3;
const START: u64 = 0;

fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; 40][..]].concat()
}

#[derive(Debug)]
struct Seen {
    old_version: u64,
    other_version: u64,
    same_extent: bool,
    outcome: MetadataOutcome,
    live: bool,
    status: Option<ReadStatus>,
    delivered: Vec<u8>,
    control_status: Option<ReadStatus>,
    control_delivered: Vec<u8>,
}

fn recovered() -> Seen {
    let replaced = (OTHER, [&object_key(OTHER)[..4], &[!OTHER; 40][..]].concat());
    let (a, replacement) = tenure_replacing(predecessor_session(), COUNT, content, Some(replaced));
    let records = shard_store(a.named, false);
    let entry = |n| {
        a.entries
            .iter()
            .find(|entry| entry.key == object_key(n))
            .expect("the checkpoint entry")
    };
    let old = entry(OLD);
    let crate::storage::recovery::delta::Record::Replace { new, .. } =
        replacement.as_ref().expect("the replacement record")
    else {
        unreachable!("the tenure returned a replacement")
    };
    let old_locator = crate::storage::extent::ExtentLocator::from_bits(old.extents[0]);
    let new_locator = crate::storage::extent::ExtentLocator::from_bits(new.extents[0]);
    let old_version = old.version;
    let other_version = new.version;
    let same_extent = old_locator.len_units() == new_locator.len_units();
    let metadata = storage(1).pool().descriptor().geometry.metadata_units();
    let old_record = crate::storage::volume_fixture::identity_bytes(
        &storage(1),
        &crate::storage::record::RecordIdentity {
            key: old.key,
            allocation: old.allocation,
            session: old.session,
            version: old.version,
        },
        &object_key(OLD)[..4],
        &[OLD; 40],
    );

    let appended = append_suffix_to(
        &records,
        (START, crate::storage::device::BlockWrite::Atomic),
        std::slice::from_ref(replacement.as_ref().expect("the replacement record")),
        None,
    );
    assert!(appended.unreserved.is_none(), "the suffix is recorded");

    let reservation = a_holds_c_registered();
    let mut card = Card::new(c_pair(), &reservation);
    fence_owner(&records);
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let storage = storage(1);
    assert_eq!(
        metadata,
        storage.pool().descriptor().geometry.metadata_units()
    );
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
    let mut status = None;
    let mut delivered = Vec::new();
    let mut control_status = None;
    let mut control_delivered = Vec::new();
    if live {
        let claimed = crate::storage::record::claim_header(
            crate::storage::record::Crc32c::detect(),
            &storage.record,
            &old_record,
        )
        .expect("the old record header");
        assert_eq!(claimed.identity.key, object_key(OLD));
        control_status = Some(ReadStatus::Complete);
        control_delivered = old_record[claimed.layout.header_bytes()
            ..claimed.layout.header_bytes() + claimed.layout.payload_len() as usize]
            .to_vec();
        let mut reader = storage.register().expect("a registration");
        let lease = lookup(&mut reader, &object_key(OTHER), 4).expect("the recovered key");
        let actual = lease.id();
        let locator =
            storage.live_pool().expect("live pool").records()[actual.slot_index()].locator();
        let at = (metadata + locator.start_unit()) as usize * crate::storage::IO_UNIT;
        a.media.borrow_mut()[at..at + old_record.len()].copy_from_slice(&old_record);
        let served = read_back(&mut volume, &control, &lease);
        status = Some(served.status);
        delivered = served.bytes;
    }
    PARK.with(|park| park.set(false));
    Seen {
        old_version,
        other_version,
        same_extent,
        outcome,
        live,
        status,
        delivered,
        control_status,
        control_delivered,
    }
}

#[test]
fn a_recovered_key_cannot_serve_the_older_key_s_record_under_its_extent() {
    let seen = recovered();
    assert!(seen.same_extent, "premise: the extent is reused");
    assert_eq!(seen.old_version, seen.other_version);
    assert_eq!(seen.outcome, MetadataOutcome::Open);
    assert!(seen.live);
    assert_eq!(
        seen.control_status,
        Some(ReadStatus::Complete),
        "premise: the old record verifies under its own identity"
    );
    assert_eq!(seen.control_delivered, content(OLD));
    assert_eq!(
        seen.status,
        Some(ReadStatus::HeaderMismatch(HeaderMismatch::Key))
    );
    assert!(seen.delivered.is_empty(), "{seen:?}");
}
