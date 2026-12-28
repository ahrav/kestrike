//! Cases over the simulated reservation registry: the Reports a bounded owner sends, and what `looked` and `member` return while its window stands, after it ends and after a withdrawal.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::super::super::device_tests::BuildScratch;
use super::super::OwnerLock;
use super::{SERVING_WITHDRAWN, WINDOW_CLOSED, draw, limits, looked, member};
use crate::failover::serving::{Operation, State};
use crate::storage::device::sim::SimControl;
use crate::storage::gate_fixture::{self, Control, Reserving, own, reserving, ticks};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{
    BUFFER, DEPTH, ServingTime, TICK, device_with, open_stepping,
};
use crate::storage::{
    BufferArena, EngineBudget, ReservationLimits, ServingAuthority, Storage, Volume,
};

const PERIOD_US: u64 = 100_000;

type Owned<'s, 'a> = Volume<'s, 'a, TestPlatform, Reserving>;

fn locked() -> (BuildScratch, OwnerLock) {
    let scratch = BuildScratch::new();
    super::super::Record::sample().write(&scratch.anchored());
    let lock = OwnerLock::acquire(scratch.path()).unwrap();
    (scratch, lock)
}

fn served<'s, 'a>(
    (storage, arena): (&'s Storage<TestPlatform>, &'a BufferArena<TestPlatform>),
    authority: ServingAuthority,
    limits: ReservationLimits,
) -> (Owned<'s, 'a>, SimControl, Control) {
    let (disk, control) = device_with(7, BUFFER);
    let (disk, registry) = reserving(disk);
    let clock = crate::storage::portable::scripted::ScriptedClock::trusted();
    let mut budget = EngineBudget::new(1 << 25);
    let disk = disk.with_limits(limits);
    let attached = Volume::attach(
        storage,
        arena,
        disk,
        clock,
        authority,
        DEPTH,
        TICK,
        &mut budget,
    );
    let mut volume = attached.map_err(|(error, _)| error).expect("attach");
    open_stepping(
        &mut volume,
        |turns| turns < 4096,
        |volume| ticks(volume, &control, 1),
    );
    (volume, control, registry)
}

/// Over one second of the boot clock the bounded owner submits 8 to 11 Reports, each at least nine tenths of a period after the last, and serves at every look. The count starts after the open, so only submissions inside that second count.
#[test]
fn a_bounded_owner_sends_a_report_each_period_for_a_second_and_serves() {
    let (_scratch, mut lock) = locked();
    let drawn = draw(&mut lock.0, own()).take(&lock.0).unwrap();
    let fixture = (&gate_fixture::storage(), &gate_fixture::arena());
    let (mut volume, control, registry) = served(fixture, drawn.authority, limits());
    let (begun, mut submits) = (Instant::now(), Vec::new());
    let mut sent = registry.borrow().reports();
    while begun.elapsed() < Duration::from_secs(1) {
        ticks(&mut volume, &control, 1);
        assert_eq!(looked(&mut volume), None);
        let now = registry.borrow().reports();
        if now != sent {
            assert_eq!(now, sent + 1, "one Report a turn at most");
            (sent, _) = (now, submits.push(begun.elapsed()));
        }
    }
    assert!((8..=11).contains(&submits.len()), "{submits:?}");
    let period = Duration::from_micros(PERIOD_US * 9 / 10);
    let spaced = submits.windows(2).all(|pair| pair[1] - pair[0] >= period);
    assert!(spaced, "{submits:?}");
    assert_eq!(volume.authority_state(), State::Serving);
    let token = volume.serving_token();
    assert!(volume.admit_authority(Operation::Get, token).is_ok());
    let stated = member().expect("the looks judged a Report window");
    assert_eq!(stated["clock"], "boottime");
    assert_eq!(stated["period_us"], PERIOD_US);
    assert_eq!(stated["deadline_us"], 1_000_000);
}
