//! The round of the stops' device case over the simulated device, and the case's two inputs.

use super::{Stopped, rounds_of, stopped_with_writes_open, storage_for, table_depth};
use crate::host::serve::STOP_WAIT_US;
use crate::storage::device::sim::{Mode, QuiesceMode, SCRIPT, SimConfig, StatusForm};
use crate::storage::volume_fixture::{arena_sized, attached};
use crate::storage::{Quiesced, ServingAuthority};

/// One round over a simulated device of 8 MiB whose queue holds the round's table: `ends` is whether the device
/// ends the round's writes behind the stop's first close, and the clock advances 1,000 microseconds a step.
fn round(depth: u32, ends: bool) -> Stopped {
    let storage = storage_for(depth);
    let arena = arena_sized(16, 16_384, depth + 8);
    let config = SimConfig {
        seed: 7,
        capacity: 8 << 20,
        queue_depth: u32::from(table_depth(depth)) + 2,
        max_transfer: 262_144,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let (disk, control) = attached(config);
    control.set_quiesce(QuiesceMode::Reset);
    let now = std::cell::Cell::new(0_u64);
    // The device moves while it holds fewer commands than the round's writes, which is while the volume opens.
    // Once the round's writes stand at it, it moves only where they are to end.
    let step = || {
        now.set(now.get() + 1_000);
        if ends || control.outstanding() < depth as usize {
            control.tick(64);
        }
    };
    let now_us = || now.get();
    let authority = ServingAuthority::fixture();
    let (stopped, _disk) = stopped_with_writes_open(
        &storage,
        &arena,
        (disk, authority),
        (depth, table_depth(depth)),
        now_us,
        step,
        10_000_000,
    );
    stopped
}

/// A stop over 32 open writes that the device ends takes all 32 terminals inside its bound and leaves none open
/// at the driver's stop, which it never asks. Over 32 writes that never end it waits its bound of 500,000
/// microseconds, takes none and asks the driver's stop with all 32 open; the volume quiesces three steps of
/// 1,000 microseconds later. A close that asked the driver's stop at once would read `DeviceStopped` with 32
/// left open in the first round too.
#[test]
fn a_round_s_stop_takes_its_writes_terminals_or_waits_its_bound_and_stops_the_device() {
    let ended = round(32, true);
    assert_eq!(
        (ended.open, ended.taken, ended.left, ended.proof),
        (32, 32, 0, Quiesced::AllReturned)
    );
    assert!(ended.waited_us < STOP_WAIT_US, "{ended:?}");
    let held = round(32, false);
    assert_eq!(
        (held.open, held.taken, held.left, held.proof),
        (32, 0, 32, Quiesced::DeviceStopped)
    );
    // The close at the bound asks the stop, and the stopped table hands its 32 terminals out 8 a close.
    assert_eq!(held.waited_us, STOP_WAIT_US + 3_000, "{held:?}");
}

/// The depths the device case runs beside its 32: a stop over 8, 46 and 172 open writes that the device ends
/// takes every terminal and asks no stop of the driver. The storage of a round holds a fill record for each
/// fill of 8 commands, 22 of them at 172; a storage of four fill records refuses the fifth fill at 46.
#[test]
fn a_round_holds_8_46_and_172_writes_open_and_its_stop_takes_each_terminal() {
    for depth in [8, 46, 172] {
        let ended = round(depth, true);
        assert_eq!(
            (ended.open, ended.taken, ended.left, ended.proof),
            (depth, depth, 0, Quiesced::AllReturned),
            "{depth}"
        );
        assert!(ended.waited_us < STOP_WAIT_US, "{depth}: {ended:?}");
    }
}

/// The rounds' variable gives its count, 12 where it is unset, and refuses a value that is no count by name.
#[test]
fn the_rounds_are_the_variable_s_count_and_twelve_where_the_variable_is_unset() {
    let stated = |text: &str| rounds_of(Some(text.into()));
    assert_eq!(rounds_of(None), Ok(12));
    assert_eq!((stated("1"), stated("40")), (Ok(1), Ok(40)));
    for refused in ["0", "1001", "twelve", ""] {
        let refusal = stated(refused).expect_err(refused);
        assert!(refusal.contains("KESTRIKE_FENCE_TRIALS"), "{refusal}");
    }
}
