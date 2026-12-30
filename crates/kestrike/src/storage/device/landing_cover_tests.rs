//! The pair cover's rows held to a count of the class pairs they give, a landing's bytes worked by hand, and a cover
//! of a write's sectors landed on the simulated device and read back from its media.

use std::collections::HashSet;

use super::landing_cover::{CLASSES, Class, land, landed, pair_cover};
use super::sim_tests::{LEN, arena, block, modeled, pick, submit, token};
use super::{Operation, PoolKind, SECTOR};

/// The class pairs that `rows` give parts `a < b`, counted from the rows alone.
fn given(rows: &[Vec<Class>], a: usize, b: usize) -> HashSet<(Class, Class)> {
    rows.iter().map(|row| (row[a], row[b])).collect()
}

#[test]
fn a_pair_cover_gives_every_two_parts_each_of_the_nine_class_pairs() {
    for parts in [1, 2, 3, 4, 8, 16, 32, 64] {
        let rows = pair_cover(parts);
        assert!(rows.iter().all(|row| row.len() == parts), "{parts} parts");
        for (at, &class) in CLASSES.iter().enumerate() {
            assert_eq!(
                rows[at],
                vec![class; parts],
                "{parts} parts: whole row {at}"
            );
        }
        for b in 0..parts {
            for a in 0..b {
                assert_eq!(
                    given(&rows, a, b).len(),
                    9,
                    "{parts} parts: parts {a} and {b} take each of the nine pairs in some row"
                );
            }
        }
        // A greedy cover of pairs over three symbols takes at most 9 ln(9 C(parts, 2)) rows, since its best row
        // gives a ninth of the pairs still lacked (Cohen and others). A cover of one row for each pair, 6 C(parts, 2)
        // rows behind the whole ones, passes that from four parts on.
        let pairs = (parts * parts.saturating_sub(1) / 2).max(1);
        let bound = 3.0 + 9.0 * (9.0 * pairs as f64).ln();
        assert!(
            (rows.len() as f64) <= bound,
            "{parts} parts: {} rows pass the greedy bound of {bound:.1}",
            rows.len()
        );
        assert_eq!(pair_cover(parts), rows, "{parts} parts: the rows are fixed");
    }
    assert_eq!(
        pair_cover(2).len(),
        9,
        "two parts take nine rows and no more"
    );
}

#[test]
fn a_landing_keeps_an_old_part_takes_a_new_part_and_gives_a_garbage_part_no_byte_of_either_image() {
    let old: Vec<u8> = (0..12).collect();
    let new: Vec<u8> = (0..12).map(|at| 100 + at).collect();
    let row = [Class::New, Class::Old, Class::Garbage];
    let bytes = landed(&old, &new, &row, 4);
    assert_eq!(
        bytes[..8],
        [100, 101, 102, 103, 4, 5, 6, 7],
        "part 0 is new, part 1 old"
    );
    assert!(
        (8..12).all(|at| bytes[at] != old[at] && bytes[at] != new[at]),
        "part 2 holds no byte of either image: {:?}",
        &bytes[8..]
    );
    assert_eq!(landed(&old, &new, &row, 4), bytes, "a landing is fixed");
    // Every byte value but two, at every place: the two images' own bytes are the ones a garbage part must miss.
    let wide: Vec<u8> = (0..=255).collect();
    let shifted: Vec<u8> = wide.iter().map(|byte| byte.wrapping_add(1)).collect();
    let garbage = landed(&wide, &shifted, &[Class::Garbage], 256);
    assert!((0..256).all(|at| garbage[at] != wide[at] && garbage[at] != shifted[at]));
}

#[test]
#[should_panic(expected = "a row names each part of both images")]
fn a_landing_refuses_a_row_that_names_another_length() {
    landed(&[0; 8], &[1; 8], &[Class::New], 4);
}

/// The class of `sector` beside its two images.
fn class_of(sector: &[u8], old: &[u8], new: &[u8]) -> Class {
    match (sector == old, sector == new) {
        (true, false) => Class::Old,
        (false, true) => Class::New,
        (false, false) => Class::Garbage,
        (true, true) => panic!("the two images agree on a sector"),
    }
}

#[test]
fn a_cover_of_a_writes_sectors_lands_each_row_on_the_device_and_the_media_show_every_pair() {
    const SECTORS: usize = LEN as usize / SECTOR;
    let start = block(1).start() as usize;
    let old: Vec<u8> = (0..3 * LEN as usize).map(|at| (at % 253) as u8).collect();
    let new: Vec<u8> = (0..LEN as usize)
        .map(|at| (at % 241) as u8 ^ 0xC3)
        .collect();
    let mut read = Vec::new();
    for row in pair_cover(SECTORS) {
        let arena = arena();
        let (mut disk, control) = modeled(1);
        control.write_device(0, &old);
        let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        control.write_host(buffer.range(LEN).unwrap().offset(), &new);
        submit(&mut disk, Operation::Write, 7, block(1), &buffer).unwrap();
        assert_eq!(land(&control, token(7), start, &row, SECTOR), new);
        control.tick(u32::MAX);
        assert!(pick(&mut disk, 8).0.is_empty(), "the landing posts nothing");
        assert_eq!(control.pending(), 0, "the dropped write leaves the device");
        let after = control.device(0, old.len());
        let end = start + LEN as usize;
        assert!(
            after[..start] == old[..start] && after[end..] == old[end..],
            "no byte outside the write's range changes"
        );
        let classes: Vec<Class> = (0..SECTORS)
            .map(|at| {
                let span = at * SECTOR..(at + 1) * SECTOR;
                class_of(
                    &after[start..end][span.clone()],
                    &old[start..end][span.clone()],
                    &new[span],
                )
            })
            .collect();
        assert_eq!(classes, row, "the media hold the row's classes");
        read.push(classes);
    }
    for b in 0..SECTORS {
        for a in 0..b {
            assert_eq!(
                given(&read, a, b).len(),
                9,
                "sectors {a} and {b} of the write"
            );
        }
    }
}
