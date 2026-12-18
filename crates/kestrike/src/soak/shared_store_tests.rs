//! Soak exercises `Reach::Shared` with a reservation double wrapping a simulated disk.

use std::cell::Cell;
use std::rc::Rc;

use super::bound::{composed, tenure};
use super::monitor_tests::fixture;
use super::store::tests::{remove, state};
use super::store::{Opened, open, reach};
use super::{SMOKE, Soak, SoakConfig, SoakFailure};
use crate::bind::{DeviceKind, NvmeBinding, OwnerLock};
use crate::failover::records::Reach;
use crate::storage::device::sim::{Media, media, sim_attached};
use crate::storage::gate_fixture::{
    Control, OwnerClock, Strategy, bounds_with, limits, own, registry, reserving_as,
};
use crate::storage::volume_fixture::{BUFFER, DEPTH, MEDIA, TICK, config_for, facts};
use crate::storage::{EngineBudget, FormatId, MetadataOutcome, Operation, Volume};

const CONFIG: SoakConfig = SoakConfig {
    seed: 0x5EED,
    keys: std::num::NonZeroU8::new(16).unwrap(),
    body_cap: 40_000,
    capacity: 8,
    pressure: 2,
    cut_every: 8,
    ..SMOKE
};

#[derive(Debug)]
struct Run {
    failure: Option<SoakFailure>,
    line: String,
    writes: usize,
    format: Option<FormatId>,
    /// The store's `attempts` value at session open.
    attempts: u32,
}

impl Run {
    fn code(&self, reason: &str) -> bool {
        self.line
            .contains(&format!("\"reason_code\": \"{reason}\""))
    }
}

/// An `ebs` binding of the multi-attach device ID, whose reach is shared.
fn shared() -> NvmeBinding {
    let serial = crate::bind::serial_of("vol-0a").unwrap();
    super::bound_tests::binding(DeviceKind::Ebs, 0x8061, &serial)
}

fn scratch(name: &str) -> (std::path::PathBuf, OwnerLock) {
    let state = state(name);
    let lock = OwnerLock::acquire(&state).unwrap();
    (state, lock)
}

fn run(lock: &mut OwnerLock, device: &Media, table: &Control) -> Run {
    let bound = shared();
    assert_eq!(reach(&bound), Reach::Shared);
    let Opened {
        session,
        mut client,
        read,
    } = open(lock, &bound).unwrap();
    let attempts = read.read().value().attempts;
    let reservations = crate::storage::ReservationLimits::new(3, 2, 10, 20).unwrap();
    let (records, kept) = composed(Reach::Shared, &mut client, read, Some(reservations));
    assert!(records.is_none(), "a shared run holds no store handle");
    assert_eq!(kept, Some(reservations));
    let (storage, _) = fixture();
    let arena = crate::storage::volume_fixture::pools_with(
        crate::storage::test_platform::TestPlatform::heap(4096),
        (16, BUFFER),
        (8, BUFFER),
        crate::storage::owner_fixture::HARDWARE_UNIT,
        2,
    );
    let (inner, control) = sim_attached(config_for(7), Rc::clone(device), facts(BUFFER));
    let disk = reserving_as(inner, table, own(), 10);
    let clock = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::new(Cell::new(0)),
    };
    let bounds = bounds_with(limits(), 1 << 40, 0);
    let authority = tenure(bounds, session, own(), Box::new(clock), None);
    let volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control.clone());
    for _ in 0..600 {
        let _ = soak.step();
        if soak.failure().is_some() {
            break;
        }
    }
    let format = soak.volume.format_id();
    let ended = soak.close();
    let text = String::from_utf8(ended.receipt.clone()).unwrap();
    Run {
        failure: ended.failure,
        line: text.lines().last().unwrap_or_default().to_owned(),
        writes: control.accepted(Operation::Write),
        format,
        attempts,
    }
}

#[test]
fn a_store_whose_session_is_below_a_shared_volume_s_roots_ends_stale_session_with_no_device_write()
{
    let device = media(MEDIA);
    let table = registry();
    let (first_state, mut first) = scratch("shared-first");
    let formatted = run(&mut first, &device, &table);
    assert_eq!(formatted.failure, None, "{formatted:?}");
    assert!(formatted.code("opened fresh"), "{formatted:?}");
    assert!(formatted.writes > 2, "fills wrote past the two roots");
    let holders: Vec<_> = (table.borrow().entries.iter())
        .map(|entry| (entry.pair, entry.holder))
        .collect();
    assert_eq!(
        holders,
        [(own(), true)],
        "the gate left the run's pair holding"
    );
    let reopened = run(&mut first, &device, &table);
    assert_eq!(reopened.failure, None, "{reopened:?}");
    assert!(reopened.code("opened cold"), "{reopened:?}");
    assert_eq!(reopened.format, formatted.format, "{reopened:?}");
    assert_eq!(reopened.attempts, formatted.attempts + 1);

    let (second_state, mut second) = scratch("shared-second");
    let before = device.borrow().clone();
    let refused = run(&mut second, &device, &table);
    assert!(refused.attempts < reopened.attempts, "{refused:?}");
    let stale = SoakFailure::Metadata {
        outcome: MetadataOutcome::StaleSession,
    };
    assert_eq!(refused.failure, Some(stale), "{refused:?}");
    assert!(refused.code("MetadataOutcome::StaleSession"), "{refused:?}");
    assert_eq!(refused.writes, 0, "{refused:?}");
    assert!(*device.borrow() == before, "the device keeps every byte");
    drop((first, second));
    remove(&first_state);
    remove(&second_state);
}
