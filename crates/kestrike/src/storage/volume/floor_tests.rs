//! RECORD-ABOVE-ROOTS at the volume: which root pairs hold a warm start behind a record, at which sessions.

use super::*;
use crate::storage::recovery::{FormatId, Labeled, Root, encode};
use crate::storage::volume_fixture::{attach_under, decoded_roots};
use crate::storage::{ServingAuthority, Slot, session_at};

const AREA: crate::storage::recovery::Layout = crate::storage::recovery::Layout {
    unit: IO_UNIT as u32,
    metadata_units: crate::storage::owner_fixture::PREFIX_UNITS,
};

/// The session of attempt `n` at generation 1, `2^32 + 2n + 2`.
fn session(n: u64) -> u64 {
    (1 << 32) + 2 * n + 2
}

/// Writes a RESET root of `generation` over `slot`, under the format ID the pair holds.
pub(super) fn place(store: &Media, slot: Slot, generation: u64) {
    let [a, b] = decoded_roots(store, AREA);
    let (format, _) = a.or(b).expect("premise: a slot holds a valid root");
    place_of(store, slot, format, generation);
}

fn place_of(store: &Media, slot: Slot, format: FormatId, generation: u64) {
    let root = Root::reset(
        generation,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    let mut block = vec![0; IO_UNIT];
    encode(Crc32c::detect(), AREA, format, &root, slot, &mut block);
    let at = slot.block() as usize * IO_UNIT;
    store.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&block);
}

/// The checkpoint of attempt 3 and a suffix of attempt 5, or none: a root of the last of them opens at every later
/// attempt, and a root one attempt above it, in either slot, ends the start `RecordBehind` at attempts below, at and
/// far above the root's. Each such start reads the two root blocks alone, writes nothing and closes admission.
#[test]
fn a_root_above_every_session_the_record_names_holds_each_warm_start_with_no_write() {
    let (store, _, named, layout, ..) = checkpointed(3);
    let clean = store.borrow().clone();
    let captured = (named.session - session(0)) / 2;
    let suffix = Suffix {
        session: session(captured + 2),
        start: 0,
        certified: 0,
        end: 1,
    };
    for (last, ancestry) in [(captured, vec![]), (captured + 2, vec![suffix])] {
        for slot in [Slot::A, Slot::B] {
            for root in [last, last + 1] {
                *store.borrow_mut() = clean.clone();
                place(&store, slot, session(root));
                let before = store.borrow().clone();
                for attempt in [last + 1, last + 2, last + 3, last + 4, last + 40] {
                    let at = format!("root {root} in {slot:?}, last {last}, attempt {attempt}");
                    let storage = sourced();
                    let buffers = arena_with(4, 9);
                    let own = session_at(1, attempt as u32);
                    assert_eq!(own.get(), session(attempt));
                    let mut authority = ServingAuthority::fixture_under(own);
                    let source = naming(named, layout, ancestry.clone());
                    authority.warm = source(&authority.session).map(Box::new);
                    let (mut volume, control) =
                        attach_under(&storage, &buffers, &store, authority).expect("attach");
                    load(&mut volume, &control);
                    let holds = root > last;
                    let expected = match holds {
                        true => MetadataOutcome::RecordBehind,
                        false => MetadataOutcome::Open,
                    };
                    assert_eq!(volume.metadata_outcome(), expected, "{at}");
                    assert_eq!(writes(&control), 0, "{at}");
                    assert!(*store.borrow() == before, "{at}: the media is unchanged");
                    if holds {
                        assert_eq!(device_reads(&control), root_probes(&volume), "{at}");
                        assert!(storage.is_closed(), "{at}");
                    }
                }
            }
        }
    }
}

/// On a shared volume a root of another format ID stands in slot A, above every session the record names, beside the
/// shard's own lower root. With both slots read the pair proves nothing and the start opens. With slot B's read failed
/// the start ends as over an unread device, which the next start reads again, and so does one behind a record that did
/// go back, whose next start with both slots read holds as such.
#[test]
fn a_high_root_beside_an_unread_slot_holds_a_start_as_unread_and_not_as_a_record_that_went_back() {
    const ATTEMPT: u32 = 40;
    let under = (ATTEMPT, Labeled::Shared);
    let (store, _, named, layout, ..) = checkpointed(3);
    let clean = store.borrow().clone();
    let unread = MetadataOutcome::SlotUnreadable { slot: Slot::B };
    let behind = MetadataOutcome::RecordBehind;
    for (case, format, read) in [
        (
            "another format ID",
            Some(FormatId([0x42; 16])),
            MetadataOutcome::Open,
        ),
        ("the shard's own", None, behind),
    ] {
        *store.borrow_mut() = clean.clone();
        match format {
            Some(format) => place_of(&store, Slot::A, format, session(ATTEMPT.into())),
            None => place(&store, Slot::A, session(ATTEMPT.into())),
        }
        let before = store.borrow().clone();
        for (fails, expected) in [(true, unread), (false, read)] {
            let (outcome, _, _, wrote) = rooted_under(&store, (named, layout), under, fails);
            assert_eq!(
                (outcome, wrote),
                (expected, 0),
                "{case}, slot B fails: {fails}"
            );
            assert!(*store.borrow() == before, "{case}: the media");
        }
    }
}

/// The generation of the whole root in slot A and in slot B of `store`, whatever the unit of its layout.
pub(crate) fn root_sessions(store: &Media) -> [Option<u64>; 2] {
    let media = store.borrow();
    let area = media.first_chunk().expect("the media hold a root area");
    let roots = crate::storage::recovery::roots(Crc32c::detect(), area);
    let whole = |read: crate::storage::recovery::RootRead| read.ok().map(|(_, root, _)| root);
    let b = roots.b.into_iter().flatten().find_map(whole);
    [whole(roots.a), b]
}

/// The units of `layout`'s delta region on `store` that hold a suffix block of the test shard at or above `session`.
pub(crate) fn blocks_from(store: &Media, layout: &Layout, session: u64) -> usize {
    let blocks = crate::storage::recovery::delta::blocks(layout);
    let media = store.borrow();
    let units = (layout.units - blocks..layout.units).map(|unit| unit as usize * IO_UNIT);
    let held = |at: &usize| {
        let unit = &media[*at..at + IO_UNIT];
        crate::storage::recovery::delta::claims(unit, shard(), session)
    };
    units.filter(held).count()
}
