use std::sync::Arc;

use super::capture::{CaptureEntry, Captured};
use super::checkpoint::{Cut, UNIT_LEN, Units, encode_counted, placed_rows_decode};
use super::checkpoint_tests::{Fed, SESSION, canon, canonical, checkpoint, entries, limits};
use super::compact_unit_tests::logical;
use super::delta::identity_of;
use super::read_mark_tests::third;
use crate::storage::device::BlockWrite;
use crate::storage::ledger::EngineBudget;
use crate::storage::record::Crc32c;
use crate::storage::tail_page::{ReadPlaces, TailPlace, member_tail};

fn members() -> Vec<(CaptureEntry, Option<TailPlace>)> {
    let mut every = entries(100);
    let place = |(at, entry): (usize, &mut CaptureEntry)| {
        (entry.extents.len() == 1).then(|| {
            entry.tail = member_tail(1 + at as u8);
            TailPlace::new(limits().payload_end - 1 - at as u64 / 9).unwrap()
        })
    };
    let places: Vec<_> = every.iter_mut().enumerate().map(place).collect();
    every.into_iter().zip(places).collect()
}

fn units(write: BlockWrite, members: &[(CaptureEntry, Option<TailPlace>)]) -> Units {
    let (mut cut, budget) = (Cut::new(), EngineBudget::unlimited());
    for (at, &(ref entry, place)) in members.iter().enumerate() {
        let visited = third(at);
        cut.push_captured(entry, Captured { visited, place }, &budget)
            .unwrap();
    }
    cut.state_marks();
    cut.state_places(limits().payload_end);
    let counted = (&cut, cut.counted());
    let seal = (Crc32c::detect(), write);
    encode_counted(seal, checkpoint(5), counted, u32::MAX, &mut Vec::new()).unwrap()
}

#[test]
fn each_unit_of_a_cut_with_places_states_form_2_and_gives_every_entry_its_place_in_both_encodings()
{
    let members = members();
    let placed = members.iter().filter(|(_, place)| place.is_some()).count();
    assert!((1..members.len()).contains(&placed), "premise: a mix");
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let units = units(write, &members);
        assert!(units.len() > 2, "premise: more than one data unit");
        let stated: Vec<Vec<u8>> = units.iter().map(|unit| logical(write, unit)).collect();
        assert_eq!(stated[0][20..24], [2, 0, 0, 0], "{write:?}: unit 0");
        assert!(stated[1..].iter().all(|unit| unit[4..8] == [2, 0, 0, 0]));
        let named = units.len() as u32;
        let mut fed = Fed::reading_under(write, units.len(), (limits(), named), 4, (SESSION, 5));
        let places = Arc::new(ReadPlaces::new(1 << 10));
        fed.decode.reading_places(Arc::clone(&places));
        for (at, unit) in units.iter().enumerate() {
            fed.land(at, &unit[..]);
        }
        let load = fed.finish();
        assert_eq!((load.verdict, &load.damage), (Ok(()), &None), "{write:?}");
        let whole = canonical(members.iter().map(|(entry, _)| entry.clone()).collect());
        let expected = super::GuardedLoad::Warm(whole);
        assert_eq!(canon(load.load()), expected, "{write:?}");
        for (entry, place) in &members {
            let read = places.of(&identity_of(entry));
            assert_eq!(read, *place, "{write:?}: slot {}", entry.slot());
        }
    }
}

#[test]
fn a_data_unit_s_rows_decode_only_where_each_member_and_no_other_entry_has_a_place() {
    let whole = members();
    let first = whole.iter().position(|(_, place)| place.is_some()).unwrap();
    let plain = whole.iter().position(|(_, place)| place.is_none()).unwrap();
    let end = limits().payload_end;
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let decode = |edit: fn(&mut Option<TailPlace>, u64), at: usize, end: u64| {
            let mut members = whole.clone();
            edit(&mut members[at].1, end);
            let units = units(write, &members);
            let unit: &[u8; UNIT_LEN] = &units[1];
            placed_rows_decode(write, unit, end)
        };
        assert!(decode(|_, _| {}, first, end), "{write:?}: as captured");
        assert!(!decode(|place, _| *place = None, first, end), "{write:?}");
        let stray = |place: &mut Option<TailPlace>, end| *place = TailPlace::new(end - 1);
        assert!(!decode(stray, plain, end), "{write:?}: no member's place");
        assert!(
            !decode(|_, _| {}, first, end - 1),
            "{write:?}: past the end"
        );
    }
}
