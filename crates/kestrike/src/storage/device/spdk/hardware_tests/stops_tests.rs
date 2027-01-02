//! The round of the stops' device case over the simulated device, and the case's two inputs.

use super::{Stopped, rounds_of, stopped_with_writes_open, storage_for, table_depth};
use crate::host::serve::STOP_WAIT_US;
use crate::storage::device::sim::{Mode, QuiesceMode, SCRIPT, SimConfig, StatusForm};
use crate::storage::volume_fixture::{arena_sized, attached};
use crate::storage::{Quiesced, ServingAuthority};

/// One round over a simulated device of 8 MiB whose queue holds the round's table. `ends` is the count of the
/// stop's steps the device holds the round's writes ahead of ending them, `None` for a device that never ends
/// them, and the clock advances 1,000 microseconds a step.
fn round(depth: u32, ends: Option<u32>) -> Stopped {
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
    // Once the round's writes stand at it, it moves only behind the steps it holds them.
    let stood = std::cell::Cell::new(0_u32);
    let step = || {
        now.set(now.get() + 1_000);
        let stands = control.outstanding() >= depth as usize;
        stood.set(stood.get() + u32::from(stands));
        if !stands || ends.is_some_and(|held| stood.get() > held) {
            control.tick(64);
        }
    };
    let now_us = || now.get();
    let authority = ServingAuthority::fixture();
    let round = stopped_with_writes_open(
        &storage,
        &arena,
        (disk, authority),
        (depth, table_depth(depth)),
        now_us,
        step,
        10_000_000,
    );
    let (stopped, _disk) =
        round.unwrap_or_else(|(refusal, _)| panic!("the round's volume attaches: {refusal:?}"));
    stopped
}

/// A stop over 32 open writes that the device ends takes all 32 terminals inside its bound and leaves none open
/// at the driver's stop, which it never asks. Over 32 writes that never end it waits its bound of 500,000
/// microseconds, takes none and asks the driver's stop with all 32 open; the volume quiesces three steps of
/// 1,000 microseconds later. A close that asked the driver's stop at once would read `DeviceStopped` with 32
/// left open in the first round too.
#[test]
fn a_round_s_stop_takes_its_writes_terminals_or_waits_its_bound_and_stops_the_device() {
    let ended = round(32, Some(0));
    assert_eq!(
        (ended.open, ended.taken, ended.left, ended.proof),
        (32, 32, 0, Quiesced::AllReturned)
    );
    assert!(ended.waited_us < STOP_WAIT_US, "{ended:?}");
    assert_eq!(ended.last_us, Some(ended.waited_us), "{ended:?}");
    let held = round(32, None);
    assert_eq!(
        (held.open, held.taken, held.left, held.proof),
        (32, 0, 32, Quiesced::DeviceStopped)
    );
    assert_eq!(held.last_us, None, "{held:?}");
    // The close at the bound asks the stop, and the stopped table hands its 32 terminals out 8 a close.
    assert_eq!(held.waited_us, STOP_WAIT_US + 3_000, "{held:?}");
}

/// The depths the device case runs beside its 32: a stop over 8, 46 and 172 open writes that the device ends
/// takes every terminal and asks no stop of the driver. The storage of a round holds a fill record for each
/// fill of 8 commands, 22 of them at 172; a storage of four fill records refuses the fifth fill at 46.
#[test]
fn a_round_holds_8_46_and_172_writes_open_and_its_stop_takes_each_terminal() {
    for depth in [8, 46, 172] {
        let ended = round(depth, Some(0));
        assert_eq!(
            (ended.open, ended.taken, ended.left, ended.proof),
            (depth, depth, 0, Quiesced::AllReturned),
            "{depth}"
        );
        assert!(ended.waited_us < STOP_WAIT_US, "{depth}: {ended:?}");
    }
}

/// A device that ends its 8 writes in the step ahead of the bound's reading: the stop clock reads 500,000
/// microseconds at the close whose own pick takes the 8 terminals. The table then holds no command and that
/// close asks no stop of the driver, and the round counts none of the 8 as taken inside the bound and states
/// the bound's reading as the last terminal's time (INSIDE-BY-READING). A round that counted every terminal of
/// a stop that all commands returned to would read 8 taken inside the bound.
#[test]
fn a_terminal_that_the_close_at_the_bound_takes_is_counted_outside_the_bound_with_its_time() {
    let late = round(8, Some(499));
    assert_eq!(
        (late.open, late.taken, late.left, late.proof),
        (8, 0, 0, Quiesced::AllReturned)
    );
    assert_eq!(
        (late.last_us, late.waited_us),
        (Some(STOP_WAIT_US), STOP_WAIT_US)
    );
    // One step earlier a reading under the bound shows the 8 taken.
    let inside = round(8, Some(498));
    assert_eq!(
        (inside.taken, inside.left, inside.proof),
        (8, 0, Quiesced::AllReturned)
    );
    assert_eq!(inside.last_us, Some(STOP_WAIT_US - 1_000), "{inside:?}");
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

/// A volume whose attach is refused hands its driver back, and the device case's round ends that driver with
/// its registration through the shared proven stop before it fails. The round runs over the scripted driver,
/// leased from a registration, with a table of no slot, which `Volume::attach` refuses ahead of any command
/// table. The refusal returns with the driver, the case's step behind the round
/// ([`volume_of`](super::super::volume_of)) disables the controller, proves it, unregisters and detaches, and
/// the case then fails by an unwind that names the attach's refusal. A round that threw the driver away would
/// unwind at the refusal with the controller still attached.
/// The case runs in a child of its own: a controller that stays attached stays so for the process's life.
#[test]
fn a_round_whose_volume_attach_is_refused_ends_its_driver_through_the_proven_stop() {
    use super::super::{CONFIG, arena_on, volume_of};
    use crate::native::{Environment, registration_tests};
    use crate::storage::device::spdk::disk::{SpdkDisk, attached};
    use crate::storage::device::spdk::disk_tests::{SCRIPT, Scripted, limits};
    use crate::storage::owner_fixture::TestPlatform;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let tests = "storage::device::spdk::hardware_tests::stops::tests";
    let name = "a_round_whose_volume_attach_is_refused_ends_its_driver_through_the_proven_stop";
    let deadline = std::time::Duration::from_secs(120);
    crate::exact_child::run(&format!("{tests}::{name}"), deadline, || {
        const ADDRESS: &str = "scripted:stops-refused-attach";
        let depth = 8;
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, depth + 8),
        );
        let mut registration = registration_tests::ready(&env, &arena);
        SCRIPT.take();
        let queue = limits(CONFIG.queue_depth);
        let disk = SpdkDisk::<Scripted>::scripted_leased(ADDRESS, queue, &mut registration);
        assert!(
            attached().contains(ADDRESS),
            "the premise: the driver is attached"
        );
        let storage = storage_for(depth);
        let held = (disk, ServingAuthority::fixture());
        let round = stopped_with_writes_open(&storage, &arena, held, (depth, 0), || 0, || {}, 1);
        let ended = catch_unwind(AssertUnwindSafe(|| drop(volume_of(round, registration))));
        let ended = ended.expect_err("a refused attach fails the case");
        let words = ended.downcast_ref::<String>().map(String::as_str);
        // A table of no slot: the attach refuses it as the command table would, ahead of any table.
        let failure = "the case's bring-up failed: the volume's attach: Table(ZeroDepth)";
        assert_eq!(words, Some(failure));
        assert!(
            !attached().contains(ADDRESS),
            "the proven stop detached the controller"
        );
    });
}
