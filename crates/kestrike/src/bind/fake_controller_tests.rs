//! The scripted controller held to what it plays: the kernel driver's removal and start, by the driver's own lines, and a function that sleeps.
//!
//! `NP` is `drivers/nvme/host/pci.c` and `NC` is `core.c` beside it, of kernel 6.12; the line numbers are those the unit's lead read the driver at, and no case here reads the kernel's source. Each expected register is worked by hand from the fields the NVM Express Base Specification gives them: a running controller's configuration `0x0046_0001` with a normal shutdown asked in its bits 15 to 14 is `0x0046_4001`, and a status with ready in bit 0 and the shutdown complete in its bits 3 to 2 is `0x9`.

use super::binder_tests::new_binder;
use super::fake_controller::{self, ACQ, ASQ, CC, CSTS, Script, Scripted};
use super::fixture::{BDF, Fixture};
use super::host::Kernel;
use super::stop_shown::Function;

/// Moves the function off the kernel's driver, or onto it, by the driver's own file.
fn driver(fixture: &Fixture, file: &str) {
    let binder = new_binder(fixture);
    let path = match file {
        "unbind" => fixture.host.unbind_file("nvme"),
        _ => fixture.host.bind_file("nvme"),
    };
    binder
        .kernel
        .write(&path, BDF)
        .expect("premise: the driver's file takes the address");
}

/// The removal of the kernel's driver over a controller that reads ready: the driver asks a normal shutdown, keeps the enable bit set, turns bus mastering off and frees (`nvme_dev_disable`, `NP` from 2785; `nvme_disable_ctrl`, `NC` 2485 to 2495). The free stood over a controller that ran.
#[test]
fn the_removal_over_a_ready_controller_asks_a_shutdown_keeps_the_enable_bit_and_frees_over_a_running_controller()
 {
    let fixture = Fixture::new(4096);
    let before = fake_controller::state(&fixture.host, BDF);
    assert_eq!((before.configuration, before.status), (0x0046_0001, 0x1));
    assert_eq!(
        before.command & 0b110,
        0b110,
        "memory decoding and bus mastering on"
    );
    driver(&fixture, "unbind");
    let after = fake_controller::state(&fixture.host, BDF);
    assert_eq!(after.frees, [(0x0046_0001, 0x1)]);
    assert_eq!((after.configuration, after.status), (0x0046_4001, 0x9));
    assert_eq!(
        after.command & 0b110,
        0b010,
        "bus mastering off, memory decoding on"
    );
    assert_eq!(
        after.writes,
        [],
        "the driver's writes are none of the binder's"
    );
}

/// The removal over a controller that reads not ready: the driver takes it for dead, writes no register and frees (`nvme_pci_ctrl_is_dead`, `NP` 2771 to 2783). The free stood over a configuration and a status that both read 0, and the configuration reads 0 behind the removal as ahead of it.
#[test]
fn the_removal_over_a_controller_that_reads_not_ready_writes_nothing_and_frees_over_registers_that_read_0()
 {
    let fixture = Fixture::new(4096);
    let controller = Scripted::on(&fixture.host, BDF).expect("a host under a test's root");
    controller.write_words(&[(CC, 0)]).unwrap();
    assert_eq!(controller.words([CC, CSTS]).unwrap(), [0, 0]);
    driver(&fixture, "unbind");
    let after = fake_controller::state(&fixture.host, BDF);
    assert_eq!(after.frees, [(0, 0)]);
    assert_eq!((after.configuration, after.status), (0, 0));
    assert_eq!(after.writes, [(CC, 0, Some("nvme".to_owned()))]);
}

/// A start of the kernel's driver writes its own two addresses of the admin queue and enables the controller (`NP` 1934 to 1938; `nvme_enable_ctrl`, `NC` 2511 to 2547): two addresses that another writer left there are gone, and the configuration is no longer 0. So is a controller that a reset made the driver start anew ahead of its removal.
#[test]
fn a_start_of_the_kernel_s_driver_writes_its_own_two_addresses_and_leaves_a_configuration_other_than_0()
 {
    let marks = [
        (CC, 0),
        (ASQ, 0xffff_f000),
        (ASQ + 4, 0xffff_ffff),
        (ACQ, 0xffff_e000),
        (ACQ + 4, 0xffff_ffff),
    ];
    let all = [ASQ, ASQ + 4, ACQ, ACQ + 4, CC];
    let fixture = Fixture::new(4096);
    let controller = Scripted::on(&fixture.host, BDF).expect("a host under a test's root");
    controller.write_words(&marks).unwrap();
    driver(&fixture, "unbind");
    let kept = [0xffff_f000, 0xffff_ffff, 0xffff_e000, 0xffff_ffff, 0];
    assert_eq!(
        controller.words(all).unwrap(),
        kept,
        "a removal writes neither"
    );
    driver(&fixture, "bind");
    let started = [0x0a5c_1000, 0x1, 0x0a5c_2000, 0x1, 0x0046_0001];
    assert_eq!(controller.words(all).unwrap(), started);

    let fixture = Fixture::new(4096);
    let controller = Scripted::on(&fixture.host, BDF).expect("a host under a test's root");
    controller.write_words(&marks).unwrap();
    fake_controller::change(&fixture.host, BDF, |state| state.script = Script::Restarted);
    driver(&fixture, "unbind");
    let restarted = [0x0a5c_1000, 0x1, 0x0a5c_2000, 0x1, 0x0046_4001];
    assert_eq!(controller.words(all).unwrap(), restarted);
    assert_eq!(
        fake_controller::state(&fixture.host, BDF).frees,
        [(0x0046_0001, 0x1)]
    );
}

/// A function asleep decodes no memory: each word of its region reads all ones and a write is lost. A write of `on` to its power control wakes one that wakes, and the wake resets its controller, which then reads disabled with nothing written; one that stays asleep reads all ones behind the write as ahead of it. The power state stands in the low two bits of the control word of the power-management capability, which the configuration space's capability list leads to.
#[test]
fn a_function_asleep_reads_all_ones_and_a_wake_resets_its_controller() {
    for wakes in [true, false] {
        let fixture = Fixture::new(4096);
        let controller = Scripted::on(&fixture.host, BDF).expect("a host under a test's root");
        fake_controller::change(&fixture.host, BDF, |state| {
            (state.power, state.wakes) = (Some(0x0003), wakes);
        });
        assert_eq!(
            controller.space::<1>(0x34).unwrap(),
            [0x40],
            "the first capability"
        );
        assert_eq!(
            controller.space::<2>(0x40).unwrap(),
            [0x01, 0x00],
            "power management, the last"
        );
        assert_eq!(controller.space::<2>(0x44).unwrap(), [0x03, 0x00], "D3hot");
        assert_eq!(controller.words([CC, CSTS]).unwrap(), [u32::MAX, u32::MAX]);
        controller.write_words(&[(CC, 0)]).unwrap();
        controller.keep_awake().unwrap();
        let (state, words) = match wakes {
            true => ([0x00, 0x00], [0, 0]),
            false => ([0x03, 0x00], [u32::MAX, u32::MAX]),
        };
        assert_eq!(controller.space::<2>(0x44).unwrap(), state);
        assert_eq!(controller.words([CC, CSTS]).unwrap(), words);
        assert_eq!(fake_controller::state(&fixture.host, BDF).woken, 1);
    }
}

/// A controller that is enabled and has not come up reads enabled and not ready, for as many reads as its state names, and ready behind them. A clear of its enable bit in that time is the one that the specification does not define, and the controller counts it; a clear behind ready is none.
#[test]
fn a_controller_that_comes_up_reads_enabled_and_not_ready_and_counts_a_clear_of_its_enable_bit_meanwhile()
 {
    let fixture = Fixture::new(4096);
    let controller = Scripted::on(&fixture.host, BDF).expect("a host under a test's root");
    let undefined = || fake_controller::state(&fixture.host, BDF).undefined;
    controller.write_words(&[(CC, 0)]).unwrap();
    assert_eq!(undefined(), 0, "a clear of a controller that reads ready");
    fake_controller::change(&fixture.host, BDF, |state| state.comes_up_in = 2);
    controller.write_words(&[(CC, 0x0046_0001)]).unwrap();
    assert_eq!(controller.words([CC, CSTS]).unwrap(), [0x0046_0001, 0x0]);
    controller.write_words(&[(CC, 0x0046_0000)]).unwrap();
    assert_eq!(
        undefined(),
        1,
        "a clear of a controller that reads enabled and not ready"
    );
    assert_eq!(controller.words([CC, CSTS]).unwrap(), [0x0046_0000, 0x0]);
    controller.write_words(&[(CC, 0x0046_0001)]).unwrap();
    assert_eq!(controller.words([CC, CSTS]).unwrap(), [0x0046_0001, 0x0]);
    assert_eq!(controller.words([CC, CSTS]).unwrap(), [0x0046_0001, 0x1]);
    controller.write_words(&[(CC, 0x0046_0000)]).unwrap();
    assert_eq!(undefined(), 1);
    assert_eq!(controller.words([CC, CSTS]).unwrap(), [0x0046_0000, 0x0]);
}

/// The two states a shutdown leaves: complete with ready still set, and, for a controller that drops ready with it, enabled and not ready with the shutdown complete. The removal of the kernel's driver asks the first for the shutdown it has and writes the second nothing, which it takes for dead (`nvme_pci_ctrl_is_dead`, `NP` 2771 to 2783), and it frees over each with the enable bit set.
#[test]
fn a_shutdown_reads_complete_with_the_enable_bit_set_and_a_controller_that_drops_ready_with_it_reads_enabled_and_not_ready()
 {
    for (script, status) in [(Script::Obeys, 0x9), (Script::ShutdownDropsReady, 0x8)] {
        let fixture = Fixture::new(4096);
        let controller = Scripted::on(&fixture.host, BDF).expect("a host under a test's root");
        fake_controller::change(&fixture.host, BDF, |state| state.script = script);
        controller.write_words(&[(CC, 0x0046_4001)]).unwrap();
        assert_eq!(controller.words([CC, CSTS]).unwrap(), [0x0046_4001, status]);
        driver(&fixture, "unbind");
        let after = fake_controller::state(&fixture.host, BDF);
        assert_eq!(after.frees, [(0x0046_4001, status)]);
        assert_eq!((after.configuration, after.status), (0x0046_4001, status));
        assert_eq!(after.undefined, 0);
    }
}
