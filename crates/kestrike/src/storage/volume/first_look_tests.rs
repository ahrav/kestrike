use super::super::super::owner_fixture::storage_shaped_as;
use super::super::super::record::Crc32c;
use super::super::super::recovery::Unwritten;
use super::super::super::volume_fixture::root_of_unit;
use super::*;
use crate::storage::foreign_images::images;

const ANOTHER_VERSION: u16 = 0x8001;
const VERSION_AT: usize = 8;
const CRC_AT: usize = 64;

fn seeded() -> Media {
    let _fill = Fill::RANDOM.hold();
    media(MEDIA)
}

fn prefix_units() -> u64 {
    let (storage, arena) = (storage_prefixed_as(FIXTURE, CHUNK_LEN), arena(16));
    let store = media(MEDIA);
    let (disk, _control) = sim_attached(config_for(7), Rc::clone(&store), facts_of(MEDIA));
    let volume = Volume::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        under(2),
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 25),
    );
    let volume = volume.map_err(|(error, _)| error).expect("attach");
    volume.descriptor.geometry.metadata_units()
}

fn formatted_under_another_prefix() -> Media {
    let store = media(MEDIA);
    let storage = storage_shaped_as(FIXTURE, CHUNK_LEN);
    assert_eq!(start_over(&store, under(1), (&storage, &arena(16))), OPENED);
    store
}

fn formatted_by_another_version() -> Media {
    let store = formatted();
    let crc = Crc32c::detect();
    for slot in 0..2 {
        let at = slot * unit() as usize;
        let block = &mut store.borrow_mut()[at..at + unit() as usize];
        block[VERSION_AT..VERSION_AT + 2].copy_from_slice(&ANOTHER_VERSION.to_le_bytes());
        block[CRC_AT..CRC_AT + 4].fill(0);
        let sum = crc.checksum(block);
        block[CRC_AT..CRC_AT + 4].copy_from_slice(&sum.to_le_bytes());
    }
    store
}

type Look = Result<Option<Unwritten>, ()>;

fn looked(store: &Media, units: u64, attempts: u32, failing: Option<usize>) -> (Look, usize) {
    let (media, facts) = (store.borrow(), facts_of(MEDIA));
    let (session, mut reads) = (session_at(1, attempts), 0);
    let grounds = (Some(&facts), units);
    let held = look::first(Crc32c::detect(), grounds, &session, |unit| {
        reads += 1;
        let at = usize::try_from(unit).expect("a unit of the look's span") * 4096;
        match failing == Some(reads - 1) {
            true => Err(()),
            false => Ok(media[at..at + 4096].to_vec()),
        }
    });
    (held, reads)
}

fn ended(start: &Start) -> Option<Unwritten> {
    match (start.held, start.outcome) {
        (Some(held), _) => Some(Unwritten::Guard(held)),
        (None, MetadataOutcome::Open) => None,
        (None, outcome) => Some(Unwritten::Roots(outcome)),
    }
}

#[test]
fn the_acquisition_s_look_ends_where_the_cold_bring_up_over_the_same_bytes_ends_with_no_write() {
    for stand_in in STAND_INS {
        let _held = stand_in.hold();
        let units = prefix_units();
        let named = |name: &str, store: Media, attempts: u32| (name.to_owned(), store, attempts);
        let mut stores = vec![
            named("zeros", media(MEDIA), 2),
            named("the seeded fill alone", seeded(), 2),
            named("a formatted volume", formatted(), 2),
            named("roots at the start's session", formatted(), 1),
            named(
                "roots of another prefix",
                formatted_under_another_prefix(),
                2,
            ),
            named(
                "roots of another version",
                formatted_by_another_version(),
                2,
            ),
        ];
        for image in images(unit() as usize) {
            let store = seeded();
            image.written(&mut store.borrow_mut());
            stores.push((image.name.clone(), store, 2));
        }
        let (mut guard, mut roots, mut passes) = (0, Vec::new(), 0);
        for (name, store, attempts) in stores {
            let case = format!("{stand_in:?} {name}");
            let before = store.borrow().clone();
            let (look, reads) = looked(&store, units, attempts, None);
            assert!(*store.borrow() == before, "{case}: the look changed a byte");
            let start = start(&store, under(attempts));
            assert_eq!(look, Ok(ended(&start)), "{case}: {start:?}");
            assert!(
                look == Ok(None) || (start.writes == 0 && *store.borrow() == before),
                "{case}: a start that the look ends wrote the volume"
            );
            let slots = 2 * unit() as usize / 4096;
            let armed = stand_in.write() == BlockWrite::Atomic;
            match look.expect("no read failed") {
                Some(Unwritten::Area) => panic!("{case}: the stand-in's facts derive an area"),
                Some(Unwritten::Roots(outcome)) => {
                    roots.push(outcome);
                    assert_eq!(reads, slots, "{case}: the decision reads the root slots");
                }
                Some(Unwritten::Guard(HeldBack::Pattern { .. })) => {
                    guard += 1;
                    assert_eq!(reads, slots, "{case}: the look ends at the root slots");
                }
                Some(Unwritten::Guard(_)) => {
                    guard += 1;
                    assert!(reads > slots, "{case}: a place decides");
                }
                None => {
                    passes += 1;
                    let places = match armed && !name.starts_with("a formatted") {
                        true => 34,
                        false => 0,
                    };
                    assert_eq!(reads, slots + places, "{case}");
                }
            }
        }
        let refused = [
            MetadataOutcome::StaleSession,
            MetadataOutcome::FormatMismatch,
            MetadataOutcome::ForeignFormat {
                slot: Slot::A,
                version: ANOTHER_VERSION,
            },
        ];
        assert_eq!(roots, refused, "{stand_in:?}");
        let expected = match stand_in.write() {
            BlockWrite::Atomic => (35, 15),
            BlockWrite::Sealed => (0, 50),
        };
        assert_eq!((guard, passes), expected, "{stand_in:?}");
    }
}

#[test]
fn a_look_returns_the_error_of_a_failed_slot_read_and_unread_for_a_failed_place_read() {
    let units = prefix_units();
    let store = seeded();
    for slot_read in 0..2 {
        let (look, reads) = looked(&store, units, 2, Some(slot_read));
        assert_eq!((look, reads), (Err(()), slot_read + 1));
    }
    let unread = Unwritten::Guard(HeldBack::Unread);
    for place_read in 2..36 {
        let (look, reads) = looked(&store, units, 2, Some(place_read));
        assert_eq!((look, reads), (Ok(Some(unread)), place_read + 1));
    }
    assert_eq!(looked(&store, units, 2, None), (Ok(None), 36));
    let unread = |_| -> Result<Vec<u8>, ()> { panic!("a look with no attach facts read a unit") };
    let no_facts = look::first(Crc32c::detect(), (None, units), &session_at(1, 2), unread);
    assert_eq!(no_facts, Ok(None));
}

#[test]
fn a_look_over_facts_whose_area_the_attach_refuses_ends_unwritten_with_no_read() {
    let units = prefix_units();
    let _one_block = OneBlock::hold(BlockWrite::Atomic);
    let (store, facts) = (seeded(), facts_of(MEDIA));
    let unread = |_| -> Result<Vec<u8>, ()> { panic!("the look read a unit of such a device") };
    let look = look::first(
        Crc32c::detect(),
        (Some(&facts), units),
        &session_at(1, 2),
        unread,
    );
    assert_eq!(look, Ok(Some(Unwritten::Area)));
    let (storage, arena) = (storage_prefixed_as(FIXTURE, CHUNK_LEN), arena(16));
    let (disk, _control) = sim_attached(config_for(7), Rc::clone(&store), facts);
    let attached = Volume::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        under(2),
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 25),
    );
    let refused = attached.map(drop).map_err(|(error, _)| error);
    assert!(
        matches!(refused, Err(crate::storage::AttachError::Metadata(_))),
        "the volume's attach refuses the same facts: {refused:?}"
    );
}

#[test]
fn a_look_over_a_sealed_area_passes_a_longer_layout_s_slot_b_that_the_cold_bring_up_refuses() {
    const LONGER: u32 = 16_384;
    let _held = StandIn::Sealed.hold();
    let units = prefix_units();
    let store = media(MEDIA);
    let session = session_at(1, 1).get();
    let root = root_of_unit(LONGER, drawn(), session, Slot::B);
    let at = LONGER as usize;
    store.borrow_mut()[at..at + root.len()].copy_from_slice(&root);
    let before = store.borrow().clone();
    assert_eq!(looked(&store, units, 2, None), (Ok(None), 2));
    let start = start(&store, under(2));
    assert_eq!(
        (ended(&start), start.writes),
        (Some(Unwritten::Roots(MetadataOutcome::FormatMismatch)), 0),
        "{start:?}"
    );
    assert!(*store.borrow() == before);
}
