use std::collections::BTreeSet;

use super::super::device::Operation;
use super::super::device::sim::{Captured, Fault, SimControl};
use super::super::failed_read_leaves_tests::{UNRECOVERED, held, reads, run};
use super::super::hit_tests::published;
use super::super::lease::ExtentLease;
use super::super::ledger::EngineBudget;
use super::super::maintain_tests::{generous, watermarks};
use super::super::owner::Storage;
use super::super::publish_tests::{TRIES, budget, key};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{Device, arena, device_byte, settle};
use super::super::writable_tests::{bytes, wide_config, wide_from};
use super::touches::{BLOCK, PAGE_TOUCHES, Touches};
use super::{ReadCount, ReadStatus};
use crate::bind::DeviceKind;

pub(super) const THREE_UNITS: usize = 9_000;

pub(super) fn storage() -> Storage<TestPlatform> {
    let mut config = wide_config(8, 128);
    config.volume.maintenance = Some(watermarks(64, 1));
    (config.volume.read_ops, config.volume.read_commands) = (4, 3);
    wide_from(2, &config)
}

pub(super) fn publish<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    n: u8,
    len: usize,
) -> ExtentLease<'s, TestPlatform> {
    for _ in 0..2 {
        let _ = storage.maintain(&mut generous());
    }
    published(storage, dev, &key(n), 0, &bytes(len, u64::from(n)))
}

pub(super) fn first_byte(
    storage: &Storage<TestPlatform>,
    lease: &ExtentLease<'_, TestPlatform>,
) -> u64 {
    let slot = lease.id().slot_index();
    device_byte(
        storage,
        storage.live_pool().unwrap().records()[slot].locator(),
    ) as u64
}

fn crossed_by_start(control: &SimControl) -> Vec<(u64, u64)> {
    let capture = control.capture();
    assert!(!capture.overflow);
    (capture.events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                operation: Operation::Read,
                device,
                ..
            } => {
                let blocks: BTreeSet<u64> = (device.start()..device.end())
                    .step_by(512)
                    .map(|byte| byte / BLOCK)
                    .collect();
                Some((device.start(), blocks.len() as u64))
            }
            _ => None,
        })
        .collect()
}

pub(super) fn turn_on(dev: &mut Device<'_, '_>) -> bool {
    let turned = (dev.volume).rewrite_in_place(true, &mut EngineBudget::unlimited());
    turned.expect("an unlimited budget holds the table")
}

pub(super) fn turn_off(dev: &mut Device<'_, '_>) {
    let mut nothing = EngineBudget::new(0);
    assert_eq!(dev.volume.rewrite_in_place(false, &mut nothing), Ok(false));
}

pub(super) fn count(dev: &Device<'_, '_>, lease: &ExtentLease<'_, TestPlatform>) -> u16 {
    let touches = dev.volume.touches.as_ref().expect("a kind that counts");
    touches.count(lease.id().slot_index())
}

#[test]
fn a_read_command_counts_each_block_its_range_crosses_and_a_repeat_counts_again() {
    const ONE_PAGE_READS: u64 = 60;
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let leases: Vec<_> = (1..=7)
        .map(|n| publish(&storage, &mut dev, n, THREE_UNITS))
        .collect();
    let small = publish(&storage, &mut dev, 8, 3_000);
    for _ in 0..ONE_PAGE_READS {
        assert_eq!(dev.read(&small), bytes(3_000, 8));
    }
    dev.control.clear_capture();
    for (at, lease) in leases.iter().enumerate() {
        for _ in 0..=at {
            assert_eq!(dev.read(lease), bytes(THREE_UNITS, at as u64 + 1));
        }
    }
    let commands = crossed_by_start(&dev.control);
    assert_eq!(commands.len(), 28, "one command a reading");
    let mut widths = BTreeSet::new();
    for (at, lease) in leases.iter().enumerate() {
        let start = first_byte(&storage, lease);
        let own: Vec<u64> = (commands.iter())
            .filter(|(first, _)| *first == start)
            .map(|(_, blocks)| *blocks)
            .collect();
        assert_eq!(own.len(), at + 1, "object {at}: its readings");
        widths.insert(own[0]);
        assert_eq!(
            u64::from(count(&dev, lease)),
            own.iter().sum::<u64>(),
            "object {at}"
        );
    }
    assert_eq!(
        widths,
        BTreeSet::from([1, 2]),
        "premise: one object lies in one block and one lies across two"
    );
    let total: u64 = commands.iter().map(|(_, blocks)| *blocks).sum();
    let report = dev.volume.read_count().expect("nvme counts");
    let total = total + ONE_PAGE_READS;
    assert_eq!(
        (report.blocks, report.stretch, report.earlier),
        (total, total, Some(0))
    );
    assert_eq!(
        (report.eligible, report.rewrites),
        (false, 0),
        "premise: a volume of mostly one-page hits, so no rewrite began a count anew"
    );
    drop((leases, small));
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_volume_on_nvme_counts_no_read_while_its_rewrites_are_off_and_counts_from_the_call_that_turns_them_on()
 {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    let lease = publish(&storage, &mut dev, 1, 3_000);
    for _ in 0..3 {
        assert_eq!(dev.read(&lease), bytes(3_000, 1));
    }
    assert_eq!(dev.volume.read_count(), None);
    assert!(dev.volume.touches.is_none(), "no table stands");
    assert!(turn_on(&mut dev));
    for _ in 0..2 {
        assert_eq!(dev.read(&lease), bytes(3_000, 1));
    }
    let on = dev.volume.read_count().expect("nvme counts");
    assert_eq!(
        (count(&dev, &lease), on.blocks, on.bytes, on.earlier),
        (2, 2, 8_192, None),
        "two reads of one page, and the three ahead of them unknown"
    );
    turn_off(&mut dev);
    assert_eq!(dev.read(&lease), bytes(3_000, 1));
    assert_eq!(dev.volume.read_count(), None);
    assert!(dev.volume.touches.is_none(), "the table went");
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn the_count_s_table_is_charged_where_the_rewrites_are_turned_on_and_a_budget_one_byte_short_leaves_them_off()
 {
    const SLOTS: usize = 8;
    const TABLE: usize = 2 * SLOTS + 8;
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    let mut short = EngineBudget::new(TABLE - 1);
    let refused = dev.volume.rewrite_in_place(true, &mut short);
    assert_eq!(
        refused.map_err(|refused| refused.requested),
        Err(TABLE),
        "two bytes a slot and one sum for the volume's one stretch"
    );
    assert_eq!((dev.volume.read_count(), short.used()), (None, 0));
    let mut exact = EngineBudget::new(TABLE);
    for _ in 0..2 {
        assert_eq!(dev.volume.rewrite_in_place(true, &mut exact), Ok(true));
        assert_eq!(exact.used(), TABLE, "the table is charged once");
    }
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn the_volume_s_second_read_of_a_failed_command_counts_into_the_object_s_slot() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let lease = publish(&storage, &mut dev, 1, 3_000);
    let from = reads(&dev.control).len();
    dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let ends = run(&mut dev, from, |at| {
        (at == 0).then_some(Fault::Status(UNRECOVERED))
    });
    assert_eq!(ends, [ReadStatus::DeviceError]);
    assert_eq!(
        reads(&dev.control).len() - from,
        2,
        "premise: a second read"
    );
    assert_eq!(
        count(&dev, &lease),
        2,
        "the failed command and the second read, one block each"
    );
    assert_eq!(dev.volume.read_count().map(|report| report.blocks), Some(2));
    drop(lease);
    settle(&mut dev.volume, &dev.control);
}

/// A hit that took its record's last bytes from memory counts the units its command read. The second read behind its
/// failed check reads every unit, and the last one begins a block here.
#[test]
fn the_second_read_behind_a_failed_check_over_kept_last_bytes_counts_every_unit_of_the_command() {
    const KEEPS: usize = 8_192;
    let mut config = wide_config(8, 128);
    config.volume.maintenance = Some(watermarks(64, 1));
    config.volume.kept_tails = 8;
    let storage = wide_from(2, &config);
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let mut leases = vec![publish(&storage, &mut dev, 1, 4_096)];
    leases.extend((2..=6).map(|n| publish(&storage, &mut dev, n, KEEPS)));
    let lease = &leases[5];
    let first = first_byte(&storage, lease);
    assert!(
        (first + KEEPS as u64).is_multiple_of(BLOCK),
        "premise: the last unit begins a block"
    );
    dev.control.damage(first, 512);
    let from = reads(&dev.control).len();
    dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let ends = run(&mut dev, from, |_| None);
    assert!(
        matches!(ends[..], [ReadStatus::HeaderMismatch(_)]),
        "{ends:?}"
    );
    assert_eq!(
        reads(&dev.control).len() - from,
        2,
        "premise: a second read"
    );
    assert_eq!(
        count(&dev, lease),
        3,
        "one block of the units ahead, then both blocks of the extent"
    );
    let report = dev.volume.read_count().expect("nvme counts");
    assert_eq!((report.blocks, report.bytes), (3, 8_192 + 12_288));
    drop(leases);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_volume_on_ebs_or_hdd_keeps_no_count() {
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd] {
        let storage = storage();
        let buffers = arena();
        let _kind = held(kind);
        let mut dev = Device::new(&storage, &buffers);
        assert_eq!(
            dev.volume.rewrite_in_place(true, &mut EngineBudget::new(0)),
            Ok(false),
            "{kind}: no table to charge"
        );
        let lease = publish(&storage, &mut dev, 1, 3_000);
        assert_eq!(dev.read(&lease), bytes(3_000, 1));
        assert_eq!(dev.volume.read_count(), None, "{kind}");
        assert!(dev.volume.touches.is_none(), "{kind}");
        drop(lease);
        settle(&mut dev.volume, &dev.control);
    }
}

#[test]
fn a_fill_that_lays_a_slot_anew_begins_its_count_at_zero() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let first = publish(&storage, &mut dev, 1, 3_000);
    for _ in 0..3 {
        assert_eq!(dev.read(&first), bytes(3_000, 1));
    }
    assert_eq!(count(&dev, &first), 3);
    let slot = first.id().slot_index();
    drop(first);
    storage
        .invalidate(&key(1), TRIES, &mut budget())
        .expect("an acknowledged invalidation");
    settle(&mut dev.volume, &dev.control);
    let mut next = None;
    for n in 2..=8 {
        let lease = publish(&storage, &mut dev, n, 3_000);
        if lease.id().slot_index() == slot {
            next = Some(lease);
            break;
        }
    }
    let next = next.expect("premise: a later fill takes the slot");
    assert_eq!(count(&dev, &next), 0);
    drop(next);
    settle(&mut dev.volume, &dev.control);
}

fn readings_to_bar(touches: &mut Touches, slot: usize, units: u32, session: u64) -> u32 {
    (1..=10_000)
        .find(|_| touches.read(Some((slot, units)), session, 0, 4_096))
        .expect("a slot reaches its bar")
}

#[test]
fn the_first_bars_of_a_tenure_s_slots_are_spread_over_one_bar_and_move_with_the_session() {
    const SLOTS: usize = 4_096;
    let bar = PAGE_TOUCHES;
    let spread = |session: u64| -> Vec<u32> {
        let mut touches = Touches::new(SLOTS, 1 << 30);
        (0..SLOTS)
            .map(|slot| readings_to_bar(&mut touches, slot, 1, session))
            .collect()
    };
    let first = spread(7 << 32 | 1);
    assert!(
        first.iter().all(|readings| (1..=bar).contains(readings)),
        "every first bar lies within one bar"
    );
    for readings in 1..=bar {
        let share = first.iter().filter(|found| **found == readings).count();
        let even = SLOTS / bar as usize;
        assert!(
            (even / 2..=even * 2).contains(&share),
            "{share} slots fall due at reading {readings}, {even} if spread evenly"
        );
    }
    let second = spread(7 << 32 | 2);
    let moved = (first.iter().zip(&second)).filter(|(a, b)| a != b).count();
    assert!(
        moved * 2 > SLOTS,
        "{moved} of {SLOTS} slots draw another bar under the next session"
    );
}

#[test]
fn a_slot_laid_anew_counts_from_zero_and_a_longer_extent_has_a_higher_bar() {
    let mut touches = Touches::new(2, 1 << 30);
    let session = 9 << 32 | 4;
    let early = readings_to_bar(&mut touches, 0, 1, session);
    touches.laid(0);
    assert_eq!(touches.count(0), 0);
    assert_eq!(
        readings_to_bar(&mut touches, 0, 1, session),
        early,
        "the draw of a slot under one session stands"
    );
    let mut many = Touches::new(1, 1 << 30);
    let mut few = Touches::new(1, 1 << 30);
    let long = readings_to_bar(&mut many, 0, 16, session);
    let short = readings_to_bar(&mut few, 0, 1, session);
    assert!(
        long > short && long <= 16 * PAGE_TOUCHES,
        "{long} readings for 16 units, {short} for one"
    );
}

#[test]
fn a_tenure_that_loaded_its_objects_reports_its_earlier_touches_as_unknown() {
    let mut touches = Touches::new(4, 1 << 30);
    touches.read(Some((1, 1)), 3, 8 * BLOCK, 4_096);
    let cold = touches.report();
    assert_eq!((cold.blocks, cold.earlier), (1, Some(0)));
    touches.loaded();
    assert_eq!(
        touches.report(),
        ReadCount {
            earlier: None,
            ..cold
        }
    );
}

#[test]
fn the_stretch_figure_is_the_most_that_one_16_gib_stretch_took() {
    let mut touches = Touches::new(4, 3 << 34);
    let stretch = 1u64 << 34;
    for _ in 0..5 {
        touches.read(None, 3, stretch + 4_096, 4_096);
    }
    touches.read(None, 3, 0, 4_096);
    touches.read(None, 3, 2 * stretch - 4_096, 8_192);
    let report = touches.report();
    assert_eq!(
        (report.blocks, report.stretch),
        (8, 7),
        "five in the second stretch, one in the first, and two blocks of a command across the edge in the stretch of its first byte"
    );
}

#[test]
fn a_volume_is_eligible_where_its_reads_move_7_500_bytes_or_more_for_each_block_touched() {
    let session = 5 << 32 | 1;
    let mut one_page = Touches::new(4, 1 << 30);
    for _ in 0..100 {
        one_page.read(Some((0, 1)), session, 0, 4_096);
    }
    let report = one_page.report();
    assert_eq!(
        (report.bytes, report.blocks, report.eligible),
        (409_600, 100, false),
        "4,096 bytes a block"
    );
    let mut two_pages = Touches::new(4, 1 << 30);
    for place in 0..16 {
        two_pages.read(None, session, place * 4_096, 8_192);
    }
    let report = two_pages.report();
    assert_eq!(
        (report.bytes, report.blocks, report.eligible),
        (131_072, 17, true),
        "two pages at each of a block's 16 places cross 17 blocks: 7,710 bytes a block"
    );
    for place in 0..16 {
        two_pages.read(None, session, place * 4_096, 4_096);
    }
    let report = two_pages.report();
    assert_eq!(
        (report.bytes, report.blocks, report.eligible),
        (196_608, 33, false),
        "as many one-page reads beside them: 5,957 bytes a block"
    );
}

#[test]
fn a_hit_is_a_source_only_at_its_bar_whole_longer_than_one_page_and_in_an_eligible_volume() {
    let mut touches = Touches::new(4, 1 << 30);
    touches.read(None, 1, 0, 8_192);
    assert!(touches.report().eligible, "premise");
    let rows = [
        ((true, true, 8_192), true),
        ((false, true, 8_192), false),
        ((true, false, 8_192), false),
        ((true, true, 4_096), false),
        ((true, true, 4_608), true),
    ];
    let mut due = 0;
    for ((at_bar, whole, len), source) in rows {
        assert_eq!(
            touches.source(at_bar, whole, len),
            source,
            "{at_bar} {whole} {len}"
        );
        due += u64::from(source);
        assert_eq!(touches.report().due, due);
    }
    let mut small = Touches::new(4, 1 << 30);
    small.read(None, 1, 0, 4_096);
    assert!(
        !small.source(true, true, 8_192),
        "a volume of one-page hits"
    );
}

#[test]
fn a_three_unit_object_s_hit_falls_due_at_its_bar_and_a_one_page_object_s_never_does() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let large = publish(&storage, &mut dev, 1, THREE_UNITS);
    for _ in 0..3 * PAGE_TOUCHES {
        assert_eq!(dev.read(&large), bytes(THREE_UNITS, 1));
    }
    let after_large = dev.volume.read_count().expect("nvme counts");
    assert!(
        after_large.eligible && after_large.due >= 1 && after_large.due == after_large.past_bar,
        "{after_large:?}"
    );
    let small = publish(&storage, &mut dev, 2, 3_000);
    for _ in 0..PAGE_TOUCHES {
        assert_eq!(dev.read(&small), bytes(3_000, 2));
    }
    let after_small = dev.volume.read_count().expect("nvme counts");
    assert!(after_small.eligible, "{after_small:?}");
    assert_eq!(after_small.due, after_large.due, "a one-page hit stays out");
    assert!(
        after_small.past_bar > after_large.past_bar,
        "the one-page object reached its bar: {after_small:?}"
    );
    drop((large, small));
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn a_volume_of_one_page_hits_is_not_eligible_and_none_of_its_hits_falls_due() {
    let storage = storage();
    let buffers = arena();
    let _kind = held(DeviceKind::Nvme);
    let mut dev = Device::new(&storage, &buffers);
    assert!(turn_on(&mut dev));
    let small = publish(&storage, &mut dev, 1, 3_000);
    for _ in 0..2 * PAGE_TOUCHES {
        assert_eq!(dev.read(&small), bytes(3_000, 1));
    }
    let report = dev.volume.read_count().expect("nvme counts");
    assert_eq!(
        (report.bytes, report.blocks, report.eligible, report.due),
        (
            u64::from(2 * PAGE_TOUCHES) * 4_096,
            u64::from(2 * PAGE_TOUCHES),
            false,
            0
        )
    );
    assert!(report.past_bar >= u64::from(PAGE_TOUCHES), "{report:?}");
    drop(small);
    settle(&mut dev.volume, &dev.control);
}

#[test]
fn behind_a_failed_or_an_abandoned_rewrite_no_hit_is_due_and_none_is_a_source() {
    let session = 9 << 32 | 4;
    for abandoned in [false, true] {
        let mut touches = Touches::new(4, 1 << 30);
        for _ in 0..2 * PAGE_TOUCHES {
            touches.read(Some((0, 2)), session, 0, 8_192);
        }
        assert!(touches.report().eligible, "premise");
        assert!(
            touches.due_now((0, 2), session, true, 8_192),
            "premise: two units stand at their whole bar of 28 blocks"
        );
        assert!(touches.source(true, true, 8_192), "premise");
        match abandoned {
            true => touches.abandoned(3),
            false => touches.failed(3),
        }
        assert!(
            !touches.due_now((0, 2), session, true, 8_192),
            "abandoned: {abandoned}"
        );
        assert!(!touches.source(true, true, 8_192), "abandoned: {abandoned}");
        touches.read(Some((0, 2)), session, 0, 8_192);
        let report = touches.report();
        assert_eq!(
            (report.due, report.blocks),
            (1, u64::from(2 * PAGE_TOUCHES) + 1),
            "the count goes on and no further hit is a source"
        );
    }
}
