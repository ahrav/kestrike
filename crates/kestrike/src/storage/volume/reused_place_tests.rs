//! These tests check what the successor serves after a partial overwrite of [`OLD`]'s extent by a fill for the same key.

use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of,
};
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::record::{Crc32c, RecordIdentity, RecordLayout};
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::{BUFFER, identity_bytes, read_back};
use crate::storage::warm_sim::{
    CAPS, append_suffix, attach_successor, block_unit, object_key, prefix, removal_of, shard_store,
    storage, tenure_a_with, tick,
};
use crate::storage::{
    ExtentLocator, IO_UNIT, MetadataOutcome, ReadStatus, Readiness, ServingAuthority,
};

use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;

const COUNT: u8 = 6;
const OLD: u8 = COUNT;
const STRANGER: u8 = 9;
const BODY: usize = 20_000;
const COMMAND: usize = BUFFER as usize;

fn content(n: u8) -> Vec<u8> {
    let body = if n == OLD { BODY } else { 40 };
    let bytes = (0..body).map(|at| n ^ (at as u8).wrapping_mul(31));
    object_key(n)[..4].iter().copied().chain(bytes).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Nothing,
    HeaderUnit,
    Payload,
    FirstPayload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Body {
    Same,
    Other,
    Matching,
    FirstPage,
}

#[derive(Debug, PartialEq, Eq)]
enum Old {
    Missing,
    Read(ReadStatus, Vec<u8>),
}

#[derive(Debug)]
struct Seen {
    live: bool,
    installed: u64,
    old: Old,
    exact: Vec<u8>,
    stranger_missing: bool,
    later: Vec<u8>,
    layout: RecordLayout,
}

struct Capped;

impl Capped {
    fn hold() -> Self {
        CAPS.with(|caps| caps.set(Some((16, BODY))));
        Self
    }
}

impl Drop for Capped {
    fn drop(&mut self) {
        CAPS.with(|caps| caps.set(None));
    }
}

fn matching(old: &[u8], at: usize) -> Vec<u8> {
    let crc = Crc32c::detect();
    let sum = |bytes: &[u8]| crc.checksum(bytes);
    let mut new = old.to_vec();
    new[at] ^= 0x5A;
    let mut basis = [(0u32, 0u32); 32];
    for bit in 0..32 {
        let mut flipped = old.to_vec();
        flipped[at + 1 + bit / 8] ^= 1 << (bit % 8);
        let (mut effect, mut mask) = (sum(&flipped) ^ sum(old), 1u32 << bit);
        for high in (0..32).rev() {
            if effect >> high & 1 == 0 {
                continue;
            }
            if basis[high].0 == 0 {
                basis[high] = (effect, mask);
                break;
            }
            effect ^= basis[high].0;
            mask ^= basis[high].1;
        }
    }
    let (mut owed, mut mask) = (sum(&new) ^ sum(old), 0u32);
    for high in (0..32).rev() {
        if owed >> high & 1 == 1 {
            owed ^= basis[high].0;
            mask ^= basis[high].1;
        }
    }
    for bit in (0..32).filter(|bit| mask >> bit & 1 == 1) {
        new[at + 1 + bit / 8] ^= 1 << (bit % 8);
    }
    assert!(
        owed == 0 && sum(&new) == sum(old) && new != old,
        "premise: other bytes with the old chunk's crc32c"
    );
    new
}

fn later_payload(layout: &RecordLayout, old: &[u8], body: Body, page: &[u8]) -> Vec<u8> {
    let header = layout.header_bytes();
    let unit = header.next_multiple_of(IO_UNIT);
    let mut payload = old.to_vec();
    match body {
        Body::Same => {}
        Body::Other => payload[4..].iter_mut().for_each(|byte| *byte = !*byte),
        Body::Matching => {
            for index in 0..layout.chunk_count() {
                let chunk = layout.chunk(index).expect("a chunk of the record");
                let (start, end) = (chunk.start as usize, chunk.end as usize);
                let (from, to) = (start.max(unit - header), end.min(COMMAND - header));
                if from + 5 <= to {
                    let crafted = matching(&old[start..end], from - start);
                    payload[start..end].copy_from_slice(&crafted);
                }
            }
        }
        Body::FirstPage => payload[unit - header..][..IO_UNIT].copy_from_slice(page),
    }
    payload
}

fn recovered(removal: bool, part: Part, body: Body) -> Seen {
    let _capped = Capped::hold();
    let a = tenure_a_with(COUNT, content);
    let records = shard_store(a.named, false);
    let entry = (a.entries.iter())
        .find(|entry| entry.key == object_key(OLD))
        .expect("the capture holds the old entry")
        .clone();
    let storage = storage(1);
    let old = content(OLD);
    let layout = storage.record.layout(4, BODY as u32);
    let stranger = RecordIdentity {
        key: object_key(STRANGER),
        allocation: entry.allocation,
        session: entry.session,
        version: 0,
    };
    let page = identity_bytes(
        &storage,
        &stranger,
        &object_key(STRANGER)[..4],
        &[STRANGER; 40],
    );
    let later = later_payload(&layout, &old, body, &page[..IO_UNIT]);
    let identity = RecordIdentity {
        key: entry.key,
        allocation: entry.allocation + 1,
        session: entry.session,
        version: entry.version + 1,
    };
    let record = identity_bytes(&storage, &identity, &later[..4], &later[4..]);
    let unit = layout.header_bytes().next_multiple_of(IO_UNIT);
    let landed = match part {
        Part::Nothing => 0..0,
        Part::HeaderUnit => 0..unit,
        Part::Payload => unit..record.len(),
        Part::FirstPayload => unit..COMMAND,
    };
    let locator = ExtentLocator::from_bits(entry.extents[0]);
    let at = (prefix() + locator.start_unit()) as usize * IO_UNIT;
    a.media.borrow_mut()[at + landed.start..at + landed.end].copy_from_slice(&record[landed]);
    if removal {
        let appended = append_suffix(&records, 0, &[removal_of(&entry)], false);
        assert!(
            appended.unreserved.is_none() && appended.blocks.len() == 1,
            "premise: the owner's suffix holds one sealed REMOVE block"
        );
        for (lsn, bytes) in &appended.blocks {
            let at = block_unit(*lsn) as usize * IO_UNIT;
            a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(bytes);
        }
    }

    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    fence_owner(&records);
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let buffers = arena_with(4, 9);
    let (mut volume, control, _) = attach_successor(&storage, &buffers, &a.media, authority, own);
    PARK.with(|park| park.set(true));
    for _ in 0..128 {
        if !volume.readiness().initializing() {
            break;
        }
        tick(&mut volume, &control);
    }
    let live = volume.metadata_outcome() == MetadataOutcome::Open
        && match volume.begin_replay(storage.feed_contract(), 0) {
            Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
            began => began == Ok(Readiness::Live),
        };
    let installed = volume.recovery_report().warm.installed;
    let (mut seen, mut exact, mut stranger_missing) = (Old::Missing, Vec::new(), false);
    if live {
        let mut reader = storage.register().expect("a registration");
        for n in 1..=COUNT {
            match lookup(&mut reader, &object_key(n), 4) {
                Ok(lease) => {
                    let delivered = read_back(&mut volume, &control, &lease);
                    if n == OLD {
                        seen = Old::Read(delivered.status, delivered.bytes);
                    } else if delivered.status == ReadStatus::Complete
                        && delivered.bytes == content(n)
                    {
                        exact.push(n);
                    }
                }
                Err(LookupError::Missing) => {}
                Err(_) => panic!("object {n}: the lookup ended other than found or missing"),
            }
        }
        let stranger = lookup(&mut reader, &object_key(STRANGER), 4).map(|_| ());
        stranger_missing = stranger == Err(LookupError::Missing);
    }
    PARK.with(|park| park.set(false));
    Seen {
        live,
        installed,
        old: seen,
        exact,
        stranger_missing,
        later,
        layout,
    }
}

fn others() -> Vec<u8> {
    (1..COUNT).collect()
}

#[test]
fn an_older_entry_restored_over_a_later_fill_s_header_unit_or_payload_hands_off_none_of_that_fill_s_bytes()
 {
    let old = content(OLD);
    let whole = recovered(false, Part::Nothing, Body::Same);
    assert_eq!(
        (whole.live, whole.installed, &whole.exact),
        (true, u64::from(COUNT), &others()),
        "premise: the warm load restores every captured entry"
    );
    assert_eq!(
        whole.old,
        Old::Read(ReadStatus::Complete, old.clone()),
        "premise: the restored entry reads whole over its own record"
    );

    let header = recovered(false, Part::HeaderUnit, Body::Same);
    assert_eq!((header.live, &header.exact), (true, &others()));
    assert!(
        matches!(&header.old, Old::Read(ReadStatus::HeaderMismatch(_), bytes) if bytes.is_empty()),
        "the later fill's header unit over the old payload, which holds the same bytes: {:?}",
        header.old
    );

    let payload = recovered(false, Part::Payload, Body::Other);
    assert_eq!((payload.live, &payload.exact), (true, &others()));
    let layout = payload.layout;
    let unit = layout.header_bytes().next_multiple_of(IO_UNIT) - layout.header_bytes();
    let changed = (0..layout.chunk_count())
        .find(|&index| {
            layout
                .chunk(index)
                .is_some_and(|chunk| chunk.end as usize > unit)
        })
        .expect("a chunk behind the header's unit");
    let kept = layout
        .chunk(changed)
        .map_or(0, |chunk| chunk.start as usize);
    assert_eq!(
        payload.old,
        Old::Read(
            ReadStatus::ChunkMismatch { index: changed },
            old[..kept].to_vec()
        ),
        "the later fill's payload commands behind the old header's unit"
    );
}

#[test]
fn a_removal_on_the_media_keeps_a_later_fill_s_first_payload_command_out_of_every_read() {
    let old = content(OLD);
    let restored = recovered(false, Part::FirstPayload, Body::Matching);
    assert!(restored.live && restored.later != old);
    assert_eq!(
        restored.old,
        Old::Read(ReadStatus::Complete, restored.later.clone()),
        "premise: the body matches the old chunks' checksums, so a restored entry reads it whole"
    );

    let excluded = recovered(true, Part::FirstPayload, Body::Matching);
    assert_eq!(
        (
            excluded.live,
            excluded.installed,
            &excluded.old,
            &excluded.exact
        ),
        (true, u64::from(COUNT) - 1, &Old::Missing, &others()),
        "a crash behind the first payload command"
    );

    let cut = recovered(true, Part::Nothing, Body::Same);
    assert_eq!(
        (cut.live, cut.installed, &cut.old, &cut.exact),
        (true, u64::from(COUNT) - 1, &Old::Missing, &others()),
        "a cut between the removal's record and the first payload command"
    );
}

#[test]
fn a_payload_unit_that_holds_a_record_s_first_page_gives_the_recovery_no_entry() {
    let old = content(OLD);
    for removal in [true, false] {
        let seen = recovered(removal, Part::FirstPayload, Body::FirstPage);
        assert_eq!(
            (
                seen.live,
                seen.stranger_missing,
                seen.installed,
                &seen.exact
            ),
            (true, true, u64::from(COUNT) - u64::from(removal), &others()),
            "removal {removal}"
        );
        match (removal, &seen.old) {
            (true, Old::Missing) => {}
            (false, Old::Read(ReadStatus::ChunkMismatch { .. }, bytes)) => {
                assert!(bytes.len() < IO_UNIT && old.starts_with(bytes), "{bytes:?}");
            }
            (_, other) => panic!("removal {removal}: {other:?}"),
        }
    }
}
