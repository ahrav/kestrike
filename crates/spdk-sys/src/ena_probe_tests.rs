//! A failed probe of the linked ENA driver frees no memory whose address the
//! device holds.
//!
//! `native/ena_probe.c` calls the driver's probe on a stand-in device, a
//! register page with a thread that plays the device's side of the read-less
//! register read, the reset handshake and the admin queue. The stand-in holds
//! an address from the driver's write of it until a reset it takes. The
//! program reads, at each reset the device takes and at the probe's return,
//! whether each held address names a reserved memory zone: the driver frees a
//! zone by releasing its reservation. It keeps the name of each zone the
//! device held at the last reset it took, and reads at the probe's return
//! how many of those zones are still reserved.
//!
//! The case states the driver's probe as this checkout's patch set leaves it,
//! so it asserts only over an install built from that patch set.
//!
//! The program runs once a row and ends itself by an alarm of 60 s, so its
//! thread outlives no case. The driver's longest wait on these paths is the
//! 200 ms of a register read whose answer does not come; an admin command and
//! each half of a reset wait the 100 ms the stand-in states. A probe meets a
//! handful of those waits and ends within about a second, a sixtieth of the
//! alarm.

use std::path::Path;
use std::process::Command;
use std::string::{String, ToString};

use crate::registry_tests::linked;
use crate::{COMMIT_PATCHES, INSTALL_PATCHES};

/// What the program read of one probe.
#[derive(Debug, PartialEq, Eq)]
struct Reading {
    /// The probe's result.
    probe: i32,
    /// The resets the driver wrote.
    resets_seen: u32,
    /// The resets the device took.
    resets_taken: u32,
    /// The held addresses that named no reserved zone at a reset the device
    /// took, summed over those resets.
    freed_at_a_reset: u32,
    /// The addresses the device holds at the probe's return.
    held_at_the_return: u32,
    /// How many of them name no reserved zone.
    freed_at_the_return: u32,
    /// How many of the zones the device held at the last reset it took are
    /// reserved at the probe's return.
    reserved_behind_the_reset: u32,
}

/// Runs the program at `binary` over the stand-in `stand_in`, whose device
/// takes `resets` resets, and returns its reading.
fn reading(binary: &Path, stand_in: &str, resets: u32) -> Reading {
    let run = Command::new(binary)
        .args([stand_in, &resets.to_string()])
        .output()
        .unwrap();
    let printed = String::from_utf8(run.stdout).unwrap();
    assert!(
        run.status.success(),
        "{stand_in}, {resets} of the two resets taken: {:?}: {printed}{}",
        run.status,
        String::from_utf8_lossy(&run.stderr)
    );
    let number = |name: &str| -> &str {
        printed
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
            .unwrap_or_else(|| std::panic!("{stand_in}: no line `{name}` in {printed}"))
    };
    Reading {
        probe: number("probe").parse().unwrap(),
        resets_seen: number("resets-seen").parse().unwrap(),
        resets_taken: number("resets-taken").parse().unwrap(),
        freed_at_a_reset: number("freed-at-a-reset").parse().unwrap(),
        held_at_the_return: number("held-at-the-return").parse().unwrap(),
        freed_at_the_return: number("freed-at-the-return").parse().unwrap(),
        reserved_behind_the_reset: number("reserved-behind-the-reset").parse().unwrap(),
    }
}

/// One error path of the probe: the stand-in that takes the probe there, the
/// error the path returns, and the addresses the device holds at the return
/// where it took the reset ahead of the frees (`held`) and where it gave
/// that reset no answer (`kept`). `held` is also, either way, the count of
/// the zones the device held at the last reset it took that the path leaves
/// reserved: the read response's alone, on a path that does not free it. At
/// the reset that opens the probe the device holds that address and no
/// other, and where it took the second reset the one address it still holds
/// is that one.
struct Row {
    stand_in: &'static str,
    error: i32,
    held: u32,
    kept: u32,
}

/// The five paths on which a probe that fails behind the admin queue's setup
/// frees memory the device holds.
///
/// `silent` takes each admin command and completes none. The command that
/// hands over the host information runs into its timeout, the queue takes
/// no command behind that, and the read of the device's attributes fails
/// with `ENODEV` in `ena_device_init`. The device holds the three queues
/// and the host information, whose command it took. That function clears
/// the read response's address register ahead of its free, so the device
/// holds nothing at the return where it took the reset.
///
/// `no-queues` states no I/O queue, and `eth_ena_dev_init` fails with
/// `EFAULT` behind the host information's command: the three queues and the
/// host information. That function's labels leave the read response
/// allocated, so the device holds its address at the return.
///
/// `no-rss` states one I/O queue and no RSS table, and `eth_ena_dev_init`
/// fails with `EOPNOTSUPP` behind the debug area's command: the three
/// queues, the host information and the debug area, with the read response
/// as above.
///
/// `no-debug-area-answer` answers as `no-rss` until the command that hands
/// over the debug area, which it takes and does not complete. The command
/// runs into its timeout, and `eth_ena_dev_init` fails as under `no-rss`,
/// at the RSS table the device's attributes do not state: the same six
/// addresses, the debug area's by a command that got no answer.
///
/// `no-event-queue` holds the event queue's zone name, so that queue's
/// reservation fails with `ENOMEM` inside `ena_com_admin_init`, behind the
/// driver's write of the submission queue's and the completion queue's
/// addresses: those two. The name, `ena_p0_mz4`, is the driver's: the port's
/// number and the count of the zones the probe reserved before, here the
/// metrics buffer, the read response and the two queues. Under a pin that
/// names or orders its zones otherwise, the name fails another reservation
/// or none, and the probe returns another error or writes no second reset,
/// so the row fails at its error or at its count of resets.
const ROWS: [Row; 5] = [
    Row {
        stand_in: "silent",
        error: -19,
        held: 0,
        kept: 4,
    },
    Row {
        stand_in: "no-queues",
        error: -14,
        held: 1,
        kept: 5,
    },
    Row {
        stand_in: "no-rss",
        error: -95,
        held: 1,
        kept: 6,
    },
    Row {
        stand_in: "no-debug-area-answer",
        error: -95,
        held: 1,
        kept: 6,
    },
    Row {
        stand_in: "no-event-queue",
        error: -12,
        held: 0,
        kept: 2,
    },
];

/// On each path the driver writes a second reset, behind the one that opens
/// the probe, and at that reset every address the device holds names a
/// reserved zone: the reset stands ahead of the frees. Where the device
/// takes the reset, it holds no address of freed memory at the probe's
/// return, and each zone it held at the reset is freed but the read
/// response's on the two paths that leave it allocated. Where the device
/// gives the reset no answer, it still holds every address and the driver
/// has freed none of that memory. Either way the probe returns the path's
/// own error.
///
/// A driver that writes no reset on a path, or frees ahead of the reset,
/// reads as freed addresses the device holds. One that frees behind a reset
/// that got no answer reads so where the reset is refused. One that resets
/// behind the free of the read response has no buffer for the reset's
/// register reads. One that frees nothing behind a reset the device took
/// reads as zones still reserved at the return. One that frees the host
/// information or the debug area where its command ran into the timeout,
/// ahead of the reset, reads as a freed address the device holds: the
/// device took the command.
#[test]
fn a_failed_probe_frees_no_memory_whose_address_the_device_holds() {
    if INSTALL_PATCHES != Some(COMMIT_PATCHES) {
        std::eprintln!(
            "the linked install's patch set {} is not this checkout's {COMMIT_PATCHES}: the case \
             asserts on the ENA driver's probe only from the install's rebuild on",
            INSTALL_PATCHES.unwrap_or("none")
        );
        return;
    }
    let binary = linked("ena_probe.o", "ena-probe", None);
    for row in ROWS {
        for (resets, held) in [(2, row.held), (1, row.kept)] {
            assert_eq!(
                reading(&binary, row.stand_in, resets),
                Reading {
                    probe: row.error,
                    resets_seen: 2,
                    resets_taken: resets,
                    freed_at_a_reset: 0,
                    held_at_the_return: held,
                    freed_at_the_return: 0,
                    reserved_behind_the_reset: row.held,
                },
                "the stand-in {} whose device takes {resets} of the two resets",
                row.stand_in
            );
        }
    }
}
