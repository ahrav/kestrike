//! The tests exercise two `Disk` instances on disjoint ranges of a shared medium.

use std::rc::Rc;

use super::sim::{
    CacheSetting, Delivery, Media, Mode, Origin, SimConfig, SimControl, SimDisk, media, sim_on,
};
use super::sim_tests::{LEN, arena, block, config, pick, submit};
use super::{DeviceRange, DeviceStatus, Disk, Operation, PoolKind, RefusalReason, SECTOR};
use crate::storage::IO_UNIT;

const RANGE: u64 = 1 << 20;
const REST: u64 = 4 * IO_UNIT as u64;
const DRIVE: usize = (2 * RANGE + REST) as usize;

fn first(at: usize) -> u8 {
    (at % 251) as u8
}

fn medium() -> Media {
    let store = media(DRIVE as u64);
    for (at, byte) in store.borrow_mut().iter_mut().enumerate() {
        *byte = first(at);
    }
    store
}

fn disk_on(store: &Media, index: u64) -> (SimDisk, SimControl) {
    sim_on(
        config(index + 1, Mode::Direct),
        Rc::clone(store),
        index * RANGE,
    )
}

fn difference(store: &Media, expected: &[u8]) -> Option<usize> {
    let store = store.borrow();
    assert_eq!(store.len(), expected.len());
    (0..expected.len()).find(|&at| store[at] != expected[at])
}

#[test]
fn each_disk_moves_a_command_s_bytes_at_its_base_plus_the_command_s_start() {
    let arena = arena();
    let store = medium();
    let mut expected: Vec<u8> = (0..DRIVE).map(first).collect();
    let start = 3 * LEN as usize;
    let mut held = Vec::new();
    for index in 0..2u64 {
        let (mut disk, control) = disk_on(&store, index);
        assert_eq!(disk.geometry().capacity, RANGE, "range {index}");
        let pattern = 0xA0 + index as u8;
        let mut write = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        write.bytes_mut().fill(pattern);
        submit(&mut disk, Operation::Write, 1, block(3), &write).unwrap();
        control.tick(1);
        let (done, _) = pick(&mut disk, 2);
        assert_eq!(done.len(), 1, "{}", control.describe());
        assert_eq!(done[0].status, DeviceStatus::Kernel(LEN as i32));
        let at = (index * RANGE) as usize + start;
        expected[at..at + LEN as usize].fill(pattern);
        assert_eq!(
            control.device(start, LEN as usize),
            vec![pattern; LEN as usize],
            "range {index}: the control reads the disk's own block"
        );
        held.push((disk, control));
    }
    assert_eq!(
        difference(&store, &expected),
        None,
        "each write lands at its base plus its start and nowhere else"
    );
    for (index, (disk, control)) in held.iter_mut().enumerate() {
        for (raw, unit, wrote) in [(2, 3, true), (3, 5, false)] {
            let mut read = arena.acquire(PoolKind::ReadResponse).unwrap();
            read.bytes_mut().fill(0x11);
            submit(disk, Operation::Read, raw, block(unit), &read).unwrap();
            control.tick(1);
            let (done, _) = pick(disk, 2);
            assert_eq!(done.len(), 1, "{}", control.describe());
            let at = index * RANGE as usize + unit as usize * LEN as usize;
            let own: Vec<u8> = match wrote {
                true => vec![0xA0 + index as u8; LEN as usize],
                false => (at..at + LEN as usize).map(first).collect(),
            };
            assert_eq!(
                read.bytes()[..LEN as usize],
                own[..],
                "range {index}, block {unit}: a read returns the medium's bytes at the base plus the start"
            );
        }
    }
    assert_eq!(
        difference(&store, &expected),
        None,
        "a read changes no byte"
    );
    let (mut again, control) = held[1].1.reattach(config(9, Mode::Direct));
    let read = arena.acquire(PoolKind::ReadResponse).unwrap();
    submit(&mut again, Operation::Read, 4, block(3), &read).unwrap();
    control.tick(1);
    assert_eq!(pick(&mut again, 2).0.len(), 1, "{}", control.describe());
    assert_eq!(
        read.bytes()[..LEN as usize],
        [0xA1; LEN as usize],
        "a reattached disk serves the range it was built on"
    );
}

#[test]
fn a_command_past_its_range_s_length_is_refused_and_moves_no_byte() {
    let arena = arena();
    let store = medium();
    let expected: Vec<u8> = (0..DRIVE).map(first).collect();
    let unit = IO_UNIT as u64;
    for index in 0..2u64 {
        let (mut disk, control) = disk_on(&store, index);
        let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        buffer.bytes_mut().fill(0xEE);
        let past = [
            DeviceRange::new(RANGE, LEN).unwrap(),
            DeviceRange::new(RANGE - unit, 2 * unit as u32).unwrap(),
        ];
        for (raw, range) in past.into_iter().enumerate() {
            for op in [Operation::Write, Operation::Read] {
                let refused = submit(&mut disk, op, raw as u64, range, &buffer).unwrap_err();
                assert_eq!(
                    refused.reason,
                    RefusalReason::InvalidRange,
                    "range {index}: a {op:?} of {range:?}"
                );
            }
        }
        assert_eq!(control.refused(Origin::Model), 4, "range {index}");
        assert_eq!(control.outstanding(), 0, "range {index}");
        let last = DeviceRange::new(RANGE - u64::from(LEN), LEN).unwrap();
        submit(&mut disk, Operation::Read, 9, last, &buffer).unwrap();
        control.tick(1);
        assert_eq!(pick(&mut disk, 2).0.len(), 1, "{}", control.describe());
        let at = ((index + 1) * RANGE) as usize - LEN as usize;
        let own: Vec<u8> = (at..at + LEN as usize).map(first).collect();
        assert_eq!(
            buffer.bytes()[..LEN as usize],
            own[..],
            "range {index}: the last block of the range is the disk's"
        );
    }
    assert_eq!(
        difference(&store, &expected),
        None,
        "a refused command moves no byte"
    );
}

#[test]
fn a_cut_of_one_disk_changes_sectors_of_its_own_range_alone() {
    let arena = arena();
    let (mut changed, mut restored) = (0, 0);
    for seed in 0..32u64 {
        let store = medium();
        let (mut disk, control) = disk_on(&store, 1);
        control.set_cache(CacheSetting {
            delivery: Delivery::Hidden,
            journal_bytes: 1 << 20,
            cost: 0,
        });
        let mut buffers = Vec::new();
        for raw in 1..=3u64 {
            let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            buffer.bytes_mut().fill(0xC0 + raw as u8);
            submit(&mut disk, Operation::Write, raw, block(raw), &buffer).unwrap();
            buffers.push(buffer);
        }
        control.tick(2);
        let before = store.borrow().clone();
        let cut = control.cut(seed);
        let after = store.borrow().clone();
        let differs = |sector: &usize| {
            before[sector * SECTOR..][..SECTOR] != after[sector * SECTOR..][..SECTOR]
        };
        let sectors: Vec<u64> = (0..DRIVE / SECTOR)
            .filter(differs)
            .map(|sector| (sector * SECTOR) as u64)
            .collect();
        let own: Vec<u64> = cut.sectors.iter().map(|sector| RANGE + sector).collect();
        assert_eq!(
            sectors, own,
            "seed {seed}: the medium's changed sectors are the cut's, counted from the disk's base"
        );
        let written = u64::from(LEN)..4 * u64::from(LEN);
        assert!(
            cut.sectors.iter().all(|sector| written.contains(sector)),
            "seed {seed}: {:?}",
            cut.sectors
        );
        changed += sectors.len();
        restored += (sectors.iter())
            .filter(|&&at| {
                let at = at as usize;
                let old: Vec<u8> = (at..at + SECTOR).map(first).collect();
                before[at..at + SECTOR] != old[..] && after[at..at + SECTOR] == old[..]
            })
            .count();
        super::sim_tests::stop(&mut disk, &control);
    }
    assert!(
        changed > 0 && restored > 0,
        "premise: cuts changed {changed} sectors and gave {restored} back to the bytes ahead of their write"
    );
}

#[test]
#[should_panic(expected = "the range is whole 4 KiB units of the medium")]
fn a_range_as_long_as_the_medium_above_byte_0_is_refused() {
    let whole = SimConfig {
        capacity: DRIVE as u64,
        ..config(1, Mode::Direct)
    };
    let _ = sim_on(whole, medium(), RANGE);
}

#[test]
#[should_panic(expected = "the range is whole 4 KiB units of the medium")]
fn a_base_off_the_4_kib_unit_is_refused() {
    let _ = sim_on(config(1, Mode::Direct), medium(), SECTOR as u64);
}
