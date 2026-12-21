use super::budget::WorkBudget;
use super::device::sim::{Fault, QuiesceMode, Unwind};
use super::device::{DeviceStatus, IO_UNIT};
use super::extent::{HOLD_LIMIT, hold_unit_limit};
use super::owner::Storage;
use super::owner_fixture::{fill_holds, held_units, largest_charge, write_holds, write_tokens};
use super::publish_tests::key;
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::volume_fixture::{BUFFER, Device, ample_io, arena_with, settle, step};
use super::writable_tests::{bytes, reserve, wide_config, wide_from, wide_over};
use crate::failover::evidence::RESERVATION_CONFLICT;

#[derive(Debug, Clone, Copy)]
enum End {
    Fault(Fault),
    Written,
    Quiesced,
    Unwound,
}

const EIO: DeviceStatus = DeviceStatus::Kernel(-5);

fn free_units(storage: &Storage<TestPlatform>) -> u64 {
    let ledger = (storage.pool_report()).and_then(|report| report.ledger);
    (ledger.expect("a live storage").raw.free / IO_UNIT) as u64
}

fn ended_fill<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u8,
    body: usize,
    end: End,
) -> ((u64, u64), usize) {
    let mut fill = reserve(storage, &key(n), 0, body).expect("premise: the reservation");
    let (start, len) = held_units(storage, fill.id());
    let slot = fill.id().slot_index();
    let tokens = write_tokens(&dev.control).len();
    let payload = bytes(body, u64::from(n));
    if let End::Unwound = end {
        dev.control.unwind_next(Some(Unwind::Submit));
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            fill.receive(&mut dev.volume, &payload, &mut ample_io())
        }))
        .is_err();
        dev.control.unwind_next(None);
        assert!(unwound, "premise: the first submit unwound");
    } else {
        assert_eq!(
            fill.receive(&mut dev.volume, &payload, &mut ample_io()),
            Ok(body),
            "premise: the fill takes its whole payload"
        );
        let first = write_tokens(&dev.control)[tokens];
        match end {
            End::Fault(fault) => dev.control.fault(first, fault),
            End::Quiesced => dev.control.hold(first),
            End::Written | End::Unwound => {}
        }
    }
    if let End::Quiesced = end {
        let mut out = Vec::with_capacity(16);
        for _ in 0..64 {
            if fill.progress(&dev.volume).outstanding_commands == 1 {
                break;
            }
            step(&mut dev.volume, &dev.control, &mut out);
            out.clear();
        }
        assert_eq!(
            fill.progress(&dev.volume).outstanding_commands,
            1,
            "premise: the held command alone is outstanding"
        );
    } else {
        settle(&mut dev.volume, &dev.control);
    }
    fill.abort();
    if matches!(end, End::Quiesced | End::Unwound) {
        dev.control.set_quiesce(QuiesceMode::Reset);
        let _ = dev.volume.close();
        settle(&mut dev.volume, &dev.control);
    }
    let reclaimed = storage
        .service(&mut WorkBudget::new(1 << 12))
        .expect("premise: service runs")
        .reclaimed_bytes;
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).expect("a slot").0,
        SlotState::Free,
        "premise: service returned the slot of the {end:?} fill"
    );
    super::attempt_tests::service(storage);
    ((start, u64::from(len)), reclaimed)
}

#[test]
fn each_write_terminal_holds_or_returns_its_fill_s_extent() {
    let deposed = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
    for (name, end, held) in [
        ("device", End::Fault(Fault::Status(EIO)), true),
        ("short", End::Fault(Fault::Short { units: 1 }), true),
        ("deposed", End::Fault(Fault::Status(deposed)), false),
        ("written", End::Written, false),
        ("quiesced", End::Quiesced, false),
        ("unwound", End::Unwound, false),
    ] {
        let storage = wide_over(2, 8, 256);
        let buffers = arena_with(4, 9);
        let mut dev = Device::new(&storage, &buffers);
        let free = free_units(&storage);
        let body = 2 * super::volume_fixture::BUFFER as usize + 1000;
        let (extent, reclaimed) = ended_fill(&storage, &mut dev, 1, body, end);
        let holds = write_holds(&storage);
        if held {
            assert_eq!(holds, (vec![extent], extent.1), "{name}");
            assert_eq!(free_units(&storage), free - extent.1, "{name}");
            assert_eq!(reclaimed, 0, "{name}: a held extent frees no byte");
        } else {
            assert_eq!(holds, (Vec::new(), 0), "{name}");
            assert_eq!(free_units(&storage), free, "{name}");
            assert_eq!(reclaimed, extent.1 as usize * IO_UNIT, "{name}");
        }
        let mut holdings = super::conservation::Holdings::default();
        storage.holdings_into(&mut holdings);
        assert_eq!(holdings.judge(&[]), Ok(()), "{name}");
    }
}

#[test]
fn seventeen_failed_fills_hold_to_the_cap_and_return_the_rest() {
    for (units, cap) in [(512, 16), (64, 4)] {
        let storage = wide_over(2, 8, units);
        let buffers = arena_with(4, 9);
        let mut dev = Device::new(&storage, &buffers);
        let free = free_units(&storage);
        let extents: Vec<(u64, u64)> = (1..=17)
            .map(|n| ended_fill(&storage, &mut dev, n, 100, End::Fault(Fault::Status(EIO))).0)
            .collect();
        assert!(
            extents.iter().all(|extent| extent.1 == 1),
            "premise: each fill takes one unit"
        );
        assert_eq!(
            write_holds(&storage),
            (extents[..cap].to_vec(), cap as u64),
            "{units}: the first {cap} failed fills hold their extents"
        );
        assert_eq!(free_units(&storage), free - cap as u64, "{units}");
        let mut holdings = super::conservation::Holdings::default();
        storage.holdings_into(&mut holdings);
        assert_eq!(holdings.judge(&[]), Ok(()), "{units}");
    }
}

#[test]
fn negative_control_a_full_hold_set_gives_the_failed_fill_s_extent_to_the_next_fill() {
    let body = 2 * super::volume_fixture::BUFFER as usize + 1000;
    for planted in [false, true] {
        let storage = wide_over(2, 8, 256);
        let buffers = arena_with(4, 9);
        let mut dev = Device::new(&storage, &buffers);
        if planted {
            fill_holds(&storage, HOLD_LIMIT);
        }
        let (failed, _) = ended_fill(&storage, &mut dev, 1, body, End::Fault(Fault::Status(EIO)));
        let next = reserve(&storage, &key(2), 0, body).expect("premise: the reservation");
        let (start, len) = held_units(&storage, next.id());
        let taken = (start, u64::from(len)) == failed;
        assert_eq!(
            taken, planted,
            "planted {planted}: the next fill of the failed fill's size takes the failed fill's extent"
        );
        next.abort();
    }
}

#[test]
fn a_hold_that_would_take_the_largest_record_s_room_above_the_clean_reserve_returns_its_extent() {
    let units = 256;
    let mut config = wide_config(8, units);
    let largest = largest_charge(&config);
    config.volume.reserve_units = units as u64 - largest;
    let storage = wide_from(2, &config);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    let free = free_units(&storage);
    assert_eq!(
        free,
        config.volume.reserve_units + largest,
        "premise: the empty volume holds the clean reserve and the largest record and no unit more"
    );
    let (extent, _) = ended_fill(&storage, &mut dev, 1, 100, End::Fault(Fault::Status(EIO)));
    assert!(
        extent.1 <= hold_unit_limit(units as u64),
        "premise: the caps admit the failed fill's extent"
    );
    assert_eq!(write_holds(&storage), (Vec::new(), 0));
    assert_eq!(free_units(&storage), free);
    let fit = reserve(&storage, &key(2), 64, 3 * BUFFER as usize);
    assert!(
        fit.is_ok(),
        "the largest record passes the clean reserve behind the failed fill: {:?}",
        fit.err()
    );
}

#[test]
fn a_hold_that_would_take_the_placeable_units_below_the_watermark_returns_its_extent() {
    let charge = largest_charge(&wide_config(8, 256)) as usize;
    let units = 256 / charge * charge;
    let mut config = wide_config(8, units);
    config.volume.maintenance = Some(super::VolumeWatermarks {
        low_units: units as u64,
        min_free_slots: 1,
        retired_units: charge as u64,
    });
    let storage = wide_from(2, &config);
    let buffers = arena_with(4, 9);
    let mut dev = Device::new(&storage, &buffers);
    let empty = storage.domain_report().expect("a watched storage");
    assert_eq!(
        (empty.placeable_units, empty.low_units),
        (units as u64, units as u64),
        "premise: the watermark is the empty volume's placeable units, so any hold takes them below it"
    );
    let (extent, _) = ended_fill(&storage, &mut dev, 1, 100, End::Fault(Fault::Status(EIO)));
    assert!(
        extent.1 <= hold_unit_limit(units as u64),
        "premise: the caps admit the failed fill's extent"
    );
    assert_eq!(write_holds(&storage), (Vec::new(), 0));
    let read = storage.domain_report().expect("a watched storage");
    assert!(
        read.placeable_units >= read.low_units,
        "the empty volume reads at its watermark behind the failed fill: {read:?}"
    );
}
