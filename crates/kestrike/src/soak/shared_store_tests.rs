use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::bound::{composed, tenure};
use super::monitor_tests::fixture;
use super::store::tests::{remove, state};
use super::store::{Opened, open, reach};
use super::{SMOKE, Soak, SoakConfig, SoakFailure};
use crate::bind::{DeviceKind, NvmeBinding, OwnerLock};
use crate::failover::evidence::Pair;
use crate::failover::records::Reach;
use crate::storage::device::sim::{Media, media, sim_attached};
use crate::storage::gate_fixture::{
    Control, OwnerClock, Strategy, bounds_with, limits, own, registry, reserving_as,
};
use crate::storage::volume_fixture::{BUFFER, DEPTH, MEDIA, TICK, config_for, facts};
use crate::storage::{EngineBudget, FormatId, Operation, Volume};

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
pub(super) struct Run {
    pub(super) failure: Option<SoakFailure>,
    pub(super) line: String,
    pub(super) writes: usize,
    pub(super) format: Option<FormatId>,
    pub(super) attempts: u32,
    pub(super) label: String,
}

impl Run {
    pub(super) fn code(&self, reason: &str) -> bool {
        self.line
            .contains(&format!("\"reason_code\": \"{reason}\""))
    }
}

fn shared() -> NvmeBinding {
    let serial = crate::bind::serial_of("vol-0a").unwrap();
    super::bound_tests::binding(DeviceKind::Ebs, 0x8061, &serial)
}

pub(super) fn scratch(name: &str) -> (PathBuf, OwnerLock) {
    let state = state(name);
    let lock = OwnerLock::acquire(&state).unwrap();
    (state, lock)
}

fn label_path(state: &Path) -> PathBuf {
    state.join("soak-store/label")
}

pub(super) fn run(lock: &mut OwnerLock, device: &Media, table: &Control) -> Run {
    run_as(lock, device, table, (own(), 10))
}

pub(super) fn run_as(
    lock: &mut OwnerLock,
    device: &Media,
    table: &Control,
    (pair, cntlid): (Pair, u16),
) -> Run {
    let bound = shared();
    assert_eq!(reach(&bound), Reach::Shared);
    let Opened {
        session,
        mut client,
        read,
    } = open(lock, &bound).unwrap();
    let attempts = read.read().value().attempts;
    let reservations = crate::storage::ReservationLimits::new(3, 2, 10, 20).unwrap();
    let (records, _) = composed(Reach::Shared, &mut client, read, Some(reservations));
    assert!(records.is_none(), "a shared run holds no store handle");
    let (storage, _) = fixture();
    let arena = crate::storage::volume_fixture::pools_with(
        crate::storage::test_platform::TestPlatform::heap(4096),
        (16, BUFFER),
        (8, BUFFER),
        crate::storage::owner_fixture::HARDWARE_UNIT,
        2,
    );
    let (inner, control) = sim_attached(config_for(7), Rc::clone(device), facts(BUFFER));
    let disk = reserving_as(inner, table, pair, cntlid);
    let clock = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::new(Cell::new(0)),
    };
    let bounds = bounds_with(limits(), 1 << 40, 0);
    let authority = tenure(bounds, session, pair, Box::new(clock), None);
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
        label: std::fs::read_to_string(label_path(lock.state_dir())).unwrap_or_default(),
    }
}

pub(super) fn formatted(name: &str, runs: u32) -> (Media, Control, PathBuf, OwnerLock, FormatId) {
    let (device, table) = (media(MEDIA), registry());
    let (state, mut lock) = scratch(name);
    let first = run(&mut lock, &device, &table);
    assert_eq!(first.failure, None, "{first:?}");
    assert!(first.code("opened fresh"), "{first:?}");
    assert!(first.writes > 2, "fills wrote past the two roots");
    for at in 1..runs {
        let again = run(&mut lock, &device, &table);
        assert_eq!(again.failure, None, "{again:?}");
        assert!(again.code("opened cold"), "{again:?}");
        assert_eq!((again.format, again.attempts), (first.format, at + 1));
    }
    let format = first.format.expect("the run's format");
    (device, table, state, lock, format)
}
