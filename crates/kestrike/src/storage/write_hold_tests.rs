use super::budget::WorkBudget;
use super::device::sim::{Fault, QuiesceMode, Unwind};
use super::device::{DeviceStatus, IO_UNIT};
use super::extent::HOLD_LIMIT;
use super::owner::Storage;
use super::owner_fixture::{fill_holds, held_units, write_holds, write_tokens};
use super::publish_tests::key;
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, ample_io, arena_with, settle, step};
use super::writable_tests::{bytes, reserve, wide_over};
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
) -> (u64, u64) {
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
    storage
        .service(&mut WorkBudget::new(1 << 12))
        .expect("premise: service runs");
    assert_eq!(
        storage.slot_state(SlotIndex(slot)).expect("a slot").0,
        SlotState::Free,
        "premise: service returned the slot of the {end:?} fill"
    );
    super::attempt_tests::service(storage);
    (start, u64::from(len))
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
        let extent = ended_fill(&storage, &mut dev, 1, body, end);
        let holds = write_holds(&storage);
        if held {
            assert_eq!(holds, (vec![extent], extent.1), "{name}");
            assert_eq!(free_units(&storage), free - extent.1, "{name}");
        } else {
            assert_eq!(holds, (Vec::new(), 0), "{name}");
            assert_eq!(free_units(&storage), free, "{name}");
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
            .map(|n| ended_fill(&storage, &mut dev, n, 100, End::Fault(Fault::Status(EIO))))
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
        let failed = ended_fill(&storage, &mut dev, 1, body, End::Fault(Fault::Status(EIO)));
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
