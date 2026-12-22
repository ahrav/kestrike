use super::super::checkpoint::{HELD, Reread};
use super::super::checkpoint_tests::{no_suffix, routing};
use super::super::{LoadCause, LoadRefusal};
use super::*;
use crate::failover::records::Layout;
use crate::failover::serving::State;
use crate::host::fallback::{Account, Verdict, decide};
use crate::storage::MetadataOutcome;

type Unit = Box<[u8; UNIT_LEN]>;

fn decode_in(write: BlockWrite, units: usize, slot_units: u32) -> SlotDecode {
    let prefix = Layout {
        slot_units,
        ..no_suffix()
    };
    SlotDecode::new(
        (Crc32c::detect(), write),
        checkpoint(CAPTURE),
        units as u32,
        READER,
        limits(),
        routing(4),
        (prefix, 0, &[]),
    )
    .unwrap()
}

fn decode_of(slot: &Slot) -> SlotDecode {
    decode_in(slot.write, slot.units.len(), units_of_rows(&slot.entries))
}

fn land(decode: &mut SlotDecode, first: usize, units: &[Unit]) {
    let bytes = units.iter().flat_map(|unit| unit.iter().copied()).collect();
    let job = decode.window(first as u32, units.len() as u32, bytes);
    settle(decode, Some(job));
}

fn land_twice(decode: &mut SlotDecode, at: usize, first: &[Unit], second: &[Unit]) {
    land(decode, at, first);
    let again = Reread::Units {
        first: at as u32,
        count: first.len() as u32,
    };
    assert_eq!(decode.take_reread(|_, _| true), Some(again));
    land(decode, at, second);
    assert_eq!(
        decode.take_reread(|_, _| true),
        None,
        "one second read a window"
    );
}

fn finish(decode: SlotDecode) -> SlotLoad {
    assert!(decode.done());
    decode.finish().expect("no helper failed")
}

fn torn_at(unit: &Unit, at: usize) -> Unit {
    let mut torn = unit.clone();
    torn[at] ^= 1;
    torn
}

fn chunk_torn(unit: &Unit) -> Unit {
    torn_at(unit, UNIT_LEN - 1)
}

fn header_torn(unit: &Unit) -> Unit {
    torn_at(unit, 0)
}

fn wide(write: BlockWrite) -> Slot {
    let full = capacity(write, ALL);
    let entries = one_tenure(full + 1, |_| 2048);
    Slot::whole(write, &entries, &[(ALL, full), (ALL, 1)])
}

fn charged_slot(write: BlockWrite) -> Slot {
    let rows = 4 * CHARGED;
    Slot::whole(write, &one_tenure(rows, sized), &fixed(write, rows, 0))
}

fn other_rows(count: usize) -> Vec<CaptureEntry> {
    let entries = (0..count).map(|at| entry(200 + at, SESSION, 60_000, sized(at)));
    entries.collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Image {
    Right,
    Torn,
    TornElsewhere,
    Another,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ruled {
    Loads(Image),
    Failed,
    Unread,
}

fn ruled(first: Image, second: Image) -> Ruled {
    let opens = |image: Image| matches!(image, Image::Right | Image::Another);
    match (opens(first), opens(second)) {
        (true, true) if first == second => Ruled::Loads(second),
        (true, true) => Ruled::Unread,
        (false, true) => Ruled::Loads(second),
        (false, false) if first == second => Ruled::Failed,
        _ => Ruled::Unread,
    }
}

#[test]
fn every_pair_of_reads_of_a_compact_unit_past_its_window_s_room_ends_as_the_unit_rule_gives() {
    let images = [
        Image::Right,
        Image::Torn,
        Image::TornElsewhere,
        Image::Another,
    ];
    for write in BOTH {
        let slot = charged_slot(write);
        let least = capacity(write, 0);
        let room = 2 * CHARGED;
        assert_eq!(slot.units.len(), 5, "{write:?}");
        let other = other_rows(least);
        let another = sealed(write, CAPTURE, 2, &data_payload(&rows_of(&other), 0));
        let image = |image: Image| match image {
            Image::Right => slot.units[2].clone(),
            Image::Torn => chunk_torn(&slot.units[2]),
            Image::TornElsewhere => torn_at(&slot.units[2], UNIT_LEN - 2),
            Image::Another => another.clone(),
        };
        let span = slot.spans[1].clone();
        for (first, second) in images.iter().flat_map(|a| images.map(|b| (*a, b))) {
            let case = format!("{write:?}, {first:?} then {second:?}");
            HELD.set(Some(Vec::new()));
            let mut decode = decode_of(&slot);
            land(&mut decode, 0, &slot.units[..1]);
            let misread = [chunk_torn(&slot.units[1]), image(first)];
            let settled = [slot.units[1].clone(), image(second)];
            land_twice(&mut decode, 1, &misread, &settled);
            assert_eq!(decode.released(), 2, "{case}: one read of two issues");
            land(&mut decode, 3, &slot.units[3..4]);
            land(&mut decode, 4, &slot.units[4..]);
            assert_eq!(decode.released(), 4, "{case}");
            let load = finish(decode);
            let held = HELD.take().unwrap();
            let rest: Vec<_> = held
                .iter()
                .filter(|window| window.0 == 2 && window.1 > 0)
                .collect();
            let ruled = ruled(first, second);
            let reread = 1 + u32::from(matches!(first, Image::Torn | Image::TornElsewhere));
            let mut kept = slot.entries[..span.start].to_vec();
            match ruled {
                Ruled::Loads(Image::Right) => kept.extend_from_slice(&slot.entries[span.clone()]),
                Ruled::Loads(_) => kept.extend_from_slice(&other),
                _ => {}
            }
            kept.extend_from_slice(&slot.entries[span.end..]);
            match ruled {
                Ruled::Loads(_) => {
                    assert_eq!(load.reread_units, reread, "{case}");
                    let stands = (load.verdict, load.installable());
                    assert_eq!(stands, (Ok(()), true), "{case}");
                    assert_eq!(
                        rest,
                        [&(2, room - least, 2 * least - room)],
                        "{case}: the rows past the room decode once"
                    );
                    assert_eq!(whole(load), GuardedLoad::Warm(canonical(kept)), "{case}");
                }
                Ruled::Failed => {
                    assert_eq!(
                        rest.len(),
                        0,
                        "{case}: the unit adds no row in either window"
                    );
                    assert_eq!(load.reread_units, 1, "{case}");
                    let stands = (load.verdict, load.installable());
                    assert_eq!(stands, (Ok(()), true), "{case}");
                    let (damage, load) = damaged(load);
                    let first = UnitDamage::Chunk { unit: 2 };
                    assert_eq!(
                        (damage.first, &damage.failed[..], &damage.unread[..]),
                        (first, &[2][..], &[][..]),
                        "{case}: the unit counts as failed once"
                    );
                    assert_eq!(load, GuardedLoad::Warm(canonical(kept)), "{case}");
                }
                Ruled::Unread => {
                    assert_eq!(
                        rest.len(),
                        0,
                        "{case}: the unit adds no row in either window"
                    );
                    assert_eq!(load.reread_units, 1, "{case}");
                    let stands = (load.verdict, load.installable());
                    assert_eq!(stands, (Ok(()), false), "{case}");
                    let (damage, load) = damaged(load);
                    assert_eq!(damage.alarm(), LoadRefusal::Unreadable, "{case}");
                    assert_eq!(
                        (&damage.failed[..], &damage.unread[..]),
                        (&[][..], &[2][..]),
                        "{case}"
                    );
                    assert_eq!(load, GuardedLoad::Warm(canonical(kept)), "{case}");
                }
            }
        }
    }
}

fn held_by(load: &SlotLoad) -> bool {
    let refusal = load.verdict.expect_err("the load refuses");
    let damage = load.damage.as_ref().expect("the load names damage");
    let verdict = decide(&Account {
        outcome: MetadataOutcome::Unloadable(refusal),
        cause: load.cause,
        unread_units: damage.unread.len() as u32,
        unread_blocks: 0,
        authority: State::Serving,
        identity: true,
        covered: true,
        cold_root: true,
    });
    matches!(verdict, Verdict::Hold(_))
}

#[test]
fn a_unit_behind_the_rows_past_its_window_s_room_counts_once_in_the_pass_of_its_read() {
    for write in BOTH {
        let full = capacity(write, ALL);
        let room = 3 * CHARGED;
        let entries = one_tenure(2 * full + 1, |_| 2048);
        let plan = [(ALL, full), (ALL, full), (ALL, 1)];
        let slot = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
            if at == 0 {
                set(payload, 0, room as u64);
                set(payload, 8, room as u64);
            }
        });
        let torn = [
            chunk_torn(&slot.units[3]),
            torn_at(&slot.units[3], UNIT_LEN - 2),
        ];
        let read = |last: &Unit| [slot.units[1].clone(), slot.units[2].clone(), last.clone()];
        for (what, second, lost) in [
            ("alike", &torn[0], (vec![3], vec![])),
            ("on other bytes", &torn[1], (vec![], vec![3])),
        ] {
            let case = format!("{write:?}, two reads that fail {what}");
            HELD.set(Some(Vec::new()));
            let mut decode = decode_in(write, 4, 4);
            land(&mut decode, 0, &slot.units[..1]);
            land_twice(&mut decode, 1, &read(&torn[0]), &read(second));
            assert_eq!(decode.released(), 2, "{case}");
            let load = finish(decode);
            let held = HELD.take().unwrap();
            let whole = (1, 0, room);
            let rest = (2, room - full, 2 * full - room);
            assert_eq!(held, [(0, 0, 0), whole, whole, rest], "{case}");
            assert_eq!(load.reread_units, 0, "{case}");
            let (damage, load) = damaged(load);
            assert_eq!((damage.failed, damage.unread), lost, "{case}");
            assert!(cold(&load), "{case}: the slot passes its charge");
        }
    }
}

fn marked(write: BlockWrite, unit: &Unit, at: usize, form: u8) -> Unit {
    let mut payload = logical(write, unit);
    (payload[4], payload[6]) = (form, 1);
    sealed(write, CAPTURE, at, &payload)
}

#[test]
fn a_read_that_names_another_form_in_one_unit_leaves_no_form_behind_once_another_read_decides_the_unit()
 {
    for write in BOTH {
        let entries = one_tenure(3 * CHARGED, sized);
        let present = twin(write, &entries);
        let compact = Slot::whole(write, &entries, &fixed(write, entries.len(), 0));
        assert_eq!((present.len(), compact.units.len()), (4, 4), "{write:?}");
        for (form, units) in [(1, &present), (0, &compact.units)] {
            let case = format!("{write:?}, a unit that names form {form}");
            let other = marked(write, &units[2], 2, form);
            let read = |first: &Unit, second: &Unit| {
                let mut decode = decode_in(write, 4, 4);
                land(&mut decode, 0, &units[..2]);
                land_twice(
                    &mut decode,
                    2,
                    std::slice::from_ref(first),
                    std::slice::from_ref(second),
                );
                land(&mut decode, 3, &units[3..]);
                finish(decode)
            };
            let load = read(&other, &units[2]);
            assert_eq!(load.reread_units, 1, "{case}");
            assert_eq!(
                whole(load),
                GuardedLoad::Warm(canonical(entries.clone())),
                "{case}: the first read names the other form"
            );

            let load = read(&chunk_torn(&units[2]), &other);
            assert_eq!(
                load.verdict,
                Ok(()),
                "{case}: the second read names the other form"
            );
            let (damage, _) = damaged(load);
            assert_eq!(
                (damage.first, &damage.failed[..], &damage.unread[..]),
                (UnitDamage::Unread { unit: 2 }, &[][..], &[2][..]),
                "{case}"
            );

            let load = read(&other, &other);
            assert_eq!(
                load.verdict,
                Err(LoadRefusal::StaleWrite),
                "{case}, control"
            );
            assert_eq!(load.cause, Some(LoadCause::Saved), "{case}, control");
            let (damage, _) = damaged(load);
            assert_eq!(
                (&damage.failed[..], &damage.unread[..]),
                (&[2][..], &[][..]),
                "{case}, control: two reads that return the unit of the other form alike"
            );
        }
    }
}

#[test]
fn a_first_read_of_unit_0_that_contradicts_the_named_count_leaves_no_mark_once_the_second_read_opens_it()
 {
    for write in BOTH {
        let slot = charged_slot(write);
        let mut payload = logical(write, &slot.units[0]);
        payload[16..20].copy_from_slice(&9u32.to_le_bytes());
        let other = sealed(write, CAPTURE, 0, &payload);
        let read = |first: &Unit, second: &Unit| {
            let mut decode = decode_of(&slot);
            land_twice(
                &mut decode,
                0,
                std::slice::from_ref(first),
                std::slice::from_ref(second),
            );
            for at in 1..slot.units.len() {
                land(&mut decode, at, &slot.units[at..at + 1]);
            }
            finish(decode)
        };
        let load = read(&other, &slot.units[0]);
        assert_eq!(load.reread_units, 1, "{write:?}");
        assert_eq!(
            whole(load),
            GuardedLoad::Warm(canonical(slot.entries.clone())),
            "{write:?}"
        );
        let load = read(&other, &other);
        assert_eq!(
            load.verdict,
            Err(LoadRefusal::StaleWrite),
            "{write:?}, control"
        );
        let (damage, _) = damaged(load);
        let units = UnitDamage::Units {
            recorded: 9,
            named: 5,
        };
        assert_eq!(
            (damage.first, damage.failed),
            (units, vec![0]),
            "{write:?}, control"
        );
    }
}

#[test]
fn a_misread_of_a_unit_of_the_other_encoding_leaves_the_slot_s_cause_to_the_units_two_reads_confirm()
 {
    for write in BOTH {
        let slot = charged_slot(write);
        let every: Vec<u32> = (0..slot.units.len() as u32).collect();
        let others: Vec<u32> = every.iter().copied().filter(|&unit| unit != 2).collect();
        let torn = chunk_torn(&slot.units[2]);
        let read = |first: &Unit, second: &Unit| {
            let named = slot.units.len();
            let mut decode = decode_in(write.other(), named, named as u32);
            for at in 0..named {
                let (first, second) = match at {
                    2 => (first, second),
                    _ => (&slot.units[at], &slot.units[at]),
                };
                land_twice(
                    &mut decode,
                    at,
                    std::slice::from_ref(first),
                    std::slice::from_ref(second),
                );
            }
            damaged(finish(decode)).0
        };
        let alike = read(&slot.units[2], &slot.units[2]);
        assert_eq!(
            (&alike.failed[..], &alike.unread[..], alike.cause()),
            (&every[..], &[][..], LoadCause::Limit),
            "{write:?}, control"
        );
        for (what, first, second) in [
            ("torn then whole", &torn, &slot.units[2]),
            ("whole then torn", &slot.units[2], &torn),
        ] {
            let damage = read(first, second);
            assert_eq!(
                (&damage.failed[..], &damage.unread[..], damage.cause()),
                (&others[..], &[2][..], LoadCause::Limit),
                "{write:?}, {what}"
            );
        }
    }
}

#[test]
fn a_contradiction_between_decoded_units_counts_as_damage_only_where_each_unit_opened_on_its_first_read()
 {
    for write in BOTH {
        let least = capacity(write, 0);
        let rows = 4 * CHARGED;
        let entries = one_tenure(rows, sized);
        let last = rows - 3 * least + 2;
        let plan = [(0, least), (0, least - 2), (0, least), (0, last)];
        let slot = Slot::whole(write, &entries, &plan);
        let read = |first: &Unit| {
            let mut decode = decode_of(&slot);
            land(&mut decode, 0, &slot.units[..1]);
            land(&mut decode, 1, std::slice::from_ref(first));
            if let Some(again) = decode.take_reread(|_, _| true) {
                assert_eq!(again, Reread::Units { first: 1, count: 1 }, "{write:?}");
                land(&mut decode, 1, &slot.units[1..2]);
            }
            for at in 2..slot.units.len() {
                land(&mut decode, at, &slot.units[at..at + 1]);
            }
            finish(decode)
        };
        let once = read(&slot.units[1]);
        assert_eq!(
            (once.verdict, once.cause, once.reread_units),
            (Err(LoadRefusal::StaleWrite), Some(LoadCause::Saved), 0),
            "{write:?}: each unit opens on its first read"
        );
        assert!(
            !held_by(&once),
            "{write:?}: the short unit drops the checkpoint"
        );
        let (damage, _) = damaged(once);
        let short = UnitDamage::Content { unit: 2 };
        assert_eq!(
            (damage.first, &damage.failed[..], &damage.unread[..]),
            (short, &[][..], &[][..]),
            "{write:?}"
        );

        let twice = read(&chunk_torn(&slot.units[1]));
        assert_eq!(
            (twice.verdict, twice.cause, twice.reread_units),
            (Err(LoadRefusal::Unreadable), None, 1),
            "{write:?}: unit 1 opens on its second read alone"
        );
        assert!(held_by(&twice), "{write:?}: the load is held");
        let (damage, _) = damaged(twice);
        assert_eq!(
            (damage.first, &damage.failed[..], &damage.unread[..]),
            (UnitDamage::Unread { unit: 1 }, &[][..], &[1][..]),
            "{write:?}: the unit that opened on its second read alone counts as unread"
        );
    }
}

fn copied(decode: &mut SlotDecode, first: usize, units: &[Unit]) -> Work {
    let mut copy = decode.spare();
    copy.reserve_exact(units.len() * UNIT_LEN);
    units
        .iter()
        .for_each(|unit| copy.extend_from_slice(&unit[..]));
    decode.window(first as u32, units.len() as u32, copy)
}

#[test]
fn a_window_that_waits_for_its_second_read_beside_a_window_that_holds_its_rest_peaks_within_the_charge()
 {
    let mask = ALL & !(1 << 5) & !(1 << 6);
    for write in BOTH {
        let least = capacity(write, 0);
        let data = (2..)
            .take_while(|&d| (d - 1) * least < d * CHARGED)
            .last()
            .unwrap();
        let rows = data * CHARGED;
        let mut plan = vec![(mask, least); data - 1];
        plan.push((mask, rows - (data - 1) * least));
        let entries = one_tenure(rows, |_| 2048);
        let slot = Slot::whole(write, &entries, &plan);
        let named = slot.units.len() as u32;
        let charged = SlotDecode::bytes((named, named), &limits(), 1, (2, UNIT_LEN)).unwrap();
        let waiting = size_of::<(u32, (Option<UnitDamage>, u32))>() + 512;
        let live = crate::instrument::live_bytes();
        crate::instrument::reset_peak();
        let mut decode = SlotDecode::new(
            (Crc32c::detect(), write),
            checkpoint(CAPTURE),
            named,
            READER,
            limits(),
            routing(1),
            (
                Layout {
                    slot_units: named,
                    ..no_suffix()
                },
                0,
                &[],
            ),
        )
        .unwrap();
        let job = copied(&mut decode, 0, &slot.units[..1]);
        settle(&mut decode, Some(job));
        for at in (1..slot.units.len() - 1).step_by(2) {
            let case = format!("{write:?}, units {at} and {}", at + 1);
            let job = copied(&mut decode, at, &slot.units[at..at + 1]);
            decode.landed(run(job));
            let torn = chunk_torn(&slot.units[at + 1]);
            let held = crate::instrument::live_bytes();
            let job = copied(&mut decode, at + 1, std::slice::from_ref(&torn));
            decode.landed(run(job));
            let again = Reread::Units {
                first: at as u32 + 1,
                count: 1,
            };
            assert_eq!(decode.pending_reread(), Some(again), "{case}");
            let waits = crate::instrument::live_bytes().wrapping_sub(held);
            assert!(
                waits <= UNIT_LEN + waiting,
                "{case}: the waiting window holds {waits} heap bytes beside a spare buffer and its failed check"
            );
            assert_eq!(decode.take_reread(|_, _| true), Some(again), "{case}");
            let job = copied(&mut decode, at + 1, &slot.units[at + 1..at + 2]);
            decode.landed(run(job));
            settle(&mut decode, None);
            assert_eq!(decode.released(), at + 2, "{case}");
        }
        for at in decode.released()..slot.units.len() {
            let job = copied(&mut decode, at, &slot.units[at..at + 1]);
            settle(&mut decode, Some(job));
        }
        let load = finish(decode);
        let peak = crate::instrument::peak_bytes().wrapping_sub(live);
        assert_eq!(load.reread_units as usize, data / 2, "{write:?}");
        assert_eq!(
            whole(load),
            GuardedLoad::Warm(canonical(entries)),
            "{write:?}"
        );
        assert!(
            peak <= charged,
            "{write:?}: {peak} heap bytes at the peak beside {charged} charged for two held windows"
        );
    }
}

#[test]
fn a_unit_behind_the_rows_past_its_window_s_room_that_is_unread_adds_no_row_in_the_pass_over_the_rest()
 {
    for write in BOTH {
        let full = capacity(write, ALL);
        let room = 3 * CHARGED;
        let entries = one_tenure(2 * full + 1, |_| 2048);
        let plan = [(ALL, full), (ALL, full), (ALL, 1)];
        let slot = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
            if at == 0 {
                set(payload, 0, room as u64);
                set(payload, 8, room as u64);
            }
        });
        let clash = rows_of(&entries[..1]);
        let another = sealed(write, CAPTURE, 3, &data_payload(&clash, ALL));
        let misread = [
            chunk_torn(&slot.units[1]),
            slot.units[2].clone(),
            slot.units[3].clone(),
        ];
        for (what, last, rows, unread) in [
            ("opens with other bytes", &another, 0, vec![1, 3]),
            ("opens alike", &slot.units[3], 1, vec![1]),
        ] {
            let case = format!("{write:?}, unit 3 {what} on the second read");
            let settled = [slot.units[1].clone(), slot.units[2].clone(), last.clone()];
            HELD.set(Some(Vec::new()));
            let mut decode = decode_in(write, 4, 4);
            land(&mut decode, 0, &slot.units[..1]);
            land_twice(&mut decode, 1, &misread, &settled);
            let load = finish(decode);
            let held = HELD.take().unwrap();
            let rest = (2, room - full, 2 * full - room + rows);
            assert_eq!(held[3], rest, "{case}: the rows of the pass over the rest");
            assert_eq!(load.slot_found as usize, 2 * full + rows, "{case}");
            assert_eq!(
                (load.verdict, load.cause, load.reread_units),
                (Err(LoadRefusal::Unreadable), None, 1),
                "{case}: unit 1 opened on its second read alone, and the slot passes its charge"
            );
            let (damage, _) = damaged(load);
            assert_eq!((damage.failed, damage.unread), (vec![], unread), "{case}");
        }
    }
}

#[test]
fn a_unit_that_opened_on_its_second_read_alone_is_unread_beside_a_unit_0_that_fails_its_counts() {
    for write in BOTH {
        let entries = one_tenure(3 * CHARGED, sized);
        let present = twin(write, &entries);
        let compact = Slot::whole(write, &entries, &fixed(write, entries.len(), 0));
        assert_eq!((present.len(), compact.units.len()), (4, 4), "{write:?}");
        let mut payload = logical(write, &compact.units[0]);
        payload[16..20].copy_from_slice(&9u32.to_le_bytes());
        let counts = sealed(write, CAPTURE, 0, &payload);
        let read = |first: &Unit| {
            let mut decode = decode_of(&compact);
            let counts = std::slice::from_ref(&counts);
            land_twice(&mut decode, 0, counts, counts);
            land(&mut decode, 1, std::slice::from_ref(first));
            if let Some(again) = decode.take_reread(|_, _| true) {
                assert_eq!(again, Reread::Units { first: 1, count: 1 }, "{write:?}");
                land(&mut decode, 1, &present[1..2]);
            }
            land(&mut decode, 2, &compact.units[2..3]);
            land(&mut decode, 3, &compact.units[3..]);
            finish(decode)
        };
        let twice = read(&chunk_torn(&present[1]));
        assert_eq!(
            (twice.verdict, twice.cause, twice.reread_units),
            (Err(LoadRefusal::Unreadable), None, 1),
            "{write:?}: unit 1 opens in form 0 on its second read alone"
        );
        assert!(held_by(&twice), "{write:?}: the load is held");
        let (damage, _) = damaged(twice);
        assert_eq!(
            (&damage.failed[..], &damage.unread[..]),
            (&[0][..], &[1][..]),
            "{write:?}: unit 0 stays failed and unit 1 counts as unread"
        );

        let once = read(&present[1]);
        assert_eq!(
            (once.verdict, once.cause, once.reread_units),
            (Err(LoadRefusal::StaleWrite), Some(LoadCause::Saved), 0),
            "{write:?}, control: each data unit opens on its first read"
        );
        let (damage, _) = damaged(once);
        assert_eq!(
            (&damage.failed[..], &damage.unread[..]),
            (&[0][..], &[][..]),
            "{write:?}, control"
        );
    }
}

#[test]
fn two_units_that_claim_one_slot_hold_the_load_where_one_of_them_opened_on_its_second_read_alone() {
    for write in BOTH {
        let least = capacity(write, 0);
        let mut entries = one_tenure(least + 1, sized);
        let mut twin = entries[0].clone();
        twin.key[9] ^= 1;
        entries.push(twin);
        let slot = Slot::whole(write, &entries, &[(0, least), (0, 2)]);
        assert_eq!(slot.units.len(), 3, "{write:?}");
        let read = |first: &Unit| {
            let mut decode = decode_of(&slot);
            land(&mut decode, 0, &slot.units[..1]);
            land(&mut decode, 1, std::slice::from_ref(first));
            if let Some(again) = decode.take_reread(|_, _| true) {
                assert_eq!(again, Reread::Units { first: 1, count: 1 }, "{write:?}");
                land(&mut decode, 1, &slot.units[1..2]);
            }
            land(&mut decode, 2, &slot.units[2..]);
            finish(decode)
        };
        let once = read(&slot.units[1]);
        assert_eq!(
            (once.verdict, once.cause, once.reread_units),
            (Err(LoadRefusal::Slot), Some(LoadCause::Saved), 0),
            "{write:?}, control: each unit opens on its first read"
        );
        assert_eq!(once.damage, None, "{write:?}, control");

        let twice = read(&chunk_torn(&slot.units[1]));
        assert_eq!(
            (twice.verdict, twice.cause, twice.reread_units),
            (Err(LoadRefusal::Unreadable), None, 1),
            "{write:?}: unit 1 opens on its second read alone"
        );
        assert!(held_by(&twice), "{write:?}: the load is held");
        let (damage, _) = damaged(twice);
        assert_eq!(
            (damage.first, &damage.failed[..], &damage.unread[..]),
            (UnitDamage::Unread { unit: 1 }, &[][..], &[1][..]),
            "{write:?}"
        );
    }
}

#[test]
fn a_compact_slot_past_its_charge_whose_unit_0_never_decoded_names_the_unit_that_opened_on_its_second_read_alone()
 {
    for write in BOTH {
        let full = capacity(write, ALL);
        let entries = one_tenure(2 * full + 1, |_| 2048);
        let plan = [(ALL, full), (ALL, full), (ALL, 1)];
        let slot = Slot::whole(write, &entries, &plan);
        let counts = [chunk_torn(&slot.units[0])];
        let misread = [
            chunk_torn(&slot.units[1]),
            slot.units[2].clone(),
            slot.units[3].clone(),
        ];
        let read = |first: &[Unit]| {
            let mut decode = decode_in(write, 4, 4);
            land_twice(&mut decode, 0, &counts, &counts);
            land(&mut decode, 1, first);
            if let Some(again) = decode.take_reread(|_, _| true) {
                assert_eq!(again, Reread::Units { first: 1, count: 3 }, "{write:?}");
                land(&mut decode, 1, &slot.units[1..]);
            }
            finish(decode)
        };
        let twice = read(&misread);
        assert_eq!(
            (twice.verdict, twice.cause, twice.reread_units),
            (Err(LoadRefusal::Unreadable), None, 1),
            "{write:?}: unit 1 opens on its second read alone"
        );
        assert!(held_by(&twice), "{write:?}: the load is held");
        let (damage, _) = damaged(twice);
        assert_eq!(
            (&damage.failed[..], &damage.unread[..]),
            (&[0][..], &[1][..]),
            "{write:?}: the refusal names unit 1"
        );

        let once = read(&slot.units[1..]);
        assert_eq!(
            (once.verdict, once.reread_units),
            (Err(LoadRefusal::StaleWrite), 0),
            "{write:?}, control: each data unit opens on its first read"
        );
    }
}

#[test]
fn a_slot_past_its_entry_cap_holds_the_load_where_a_unit_opened_on_its_second_read_alone() {
    for write in BOTH {
        let least = capacity(write, 0);
        let entries = one_tenure(least + 2, sized);
        let slot = Slot::whole(write, &entries, &[(0, least), (0, 2)]);
        assert_eq!(slot.units.len(), 3, "{write:?}");
        let read = |first: &Unit| {
            let prefix = Layout {
                slot_units: units_of_rows(&slot.entries),
                ..no_suffix()
            };
            let limits = super::super::LoadLimits {
                n_max: entries.len() - 1,
                ..limits()
            };
            let mut decode = SlotDecode::new(
                (Crc32c::detect(), write),
                checkpoint(CAPTURE),
                slot.units.len() as u32,
                READER,
                limits,
                routing(4),
                (prefix, 0, &[]),
            )
            .unwrap();
            land(&mut decode, 0, &slot.units[..1]);
            land(&mut decode, 1, std::slice::from_ref(first));
            if let Some(again) = decode.take_reread(|_, _| true) {
                assert_eq!(again, Reread::Units { first: 1, count: 1 }, "{write:?}");
                land(&mut decode, 1, &slot.units[1..2]);
            }
            land(&mut decode, 2, &slot.units[2..]);
            finish(decode)
        };
        let once = read(&slot.units[1]);
        assert_eq!(
            (once.verdict, once.cause, once.reread_units),
            (Err(LoadRefusal::Entries), Some(LoadCause::Limit), 0),
            "{write:?}, control: each unit opens on its first read"
        );

        let twice = read(&chunk_torn(&slot.units[1]));
        assert_eq!(
            (twice.verdict, twice.cause, twice.reread_units),
            (Err(LoadRefusal::Unreadable), None, 1),
            "{write:?}: unit 1 opens on its second read alone"
        );
        assert!(held_by(&twice), "{write:?}: the load is held");
        let (damage, _) = damaged(twice);
        assert_eq!(
            (damage.first, &damage.failed[..], &damage.unread[..]),
            (UnitDamage::Unread { unit: 1 }, &[][..], &[1][..]),
            "{write:?}"
        );
    }
}
