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
//! The case states the probe of a driver built from the patch that defines
//! the probe's mark, so the crate compiles this module only where the linked
//! driver defines that mark, under `cfg(spdk_sys_ena_probe_marked)`. Over a
//! driver without the mark the case stands in no listing of the crate's
//! cases and reads as neither passed nor run.
//!
//! The program runs once a row and ends itself by an alarm of 60 s, so its
//! thread outlives no case. The stand-in states one value of each timeout
//! for a run. A run whose device answers a reset states the largest value
//! its capabilities hold for a reset, 3.1 s, and a run whose device
//! completes an admin command the largest for a command, 1.5 s: an answer
//! that comes late, where the device's thread lost a turn on a loaded host,
//! still comes inside them. Where such a run leaves a later reset or
//! command without an answer, the driver waits that timeout out, once for
//! each such wait: 3.1 s in a run whose device takes one of the two resets,
//! 1.5 s for the debug area's command. A run whose device completes no
//! command states 100 ms for a command, which the driver waits out. The
//! driver's wait for a register read's answer is its own 200 ms, which no
//! capability states. A probe meets a handful of those waits and ends
//! within about five seconds, a twelfth of the alarm.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::string::String;

use crate::registry_tests::link;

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

/// Runs the program at `binary` over the stand-in `stand_in` with the words
/// `answer`, which state how its device meets a second reset, and returns
/// its reading.
fn reading(binary: &Path, stand_in: &str, answer: &[&str]) -> Reading {
    let run = Command::new(binary)
        .arg(stand_in)
        .args(answer)
        .output()
        .unwrap();
    let printed = String::from_utf8(run.stdout).unwrap();
    assert!(
        run.status.success(),
        "{stand_in} {answer:?}: {:?}: {printed}{}",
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
/// where it took the reset ahead of the frees (`held`) and where it took no
/// second reset (`kept`).
///
/// `held` is the read response's address alone, on a path that does not
/// free its zone, and is so also the count of the zones the device held at
/// the reset it took that the path leaves reserved. `kept` is every address
/// the driver wrote, the read response's among them on every path: that
/// zone is freed only behind a reset that completed. The device holds it
/// from ahead of the reset that opens the probe, so where it took no second
/// reset, the one zone it held at the last reset it took is reserved.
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
        kept: 5,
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
        kept: 3,
    },
];

/// On each path the driver writes a second reset, behind the one that opens
/// the probe, and at that reset every address the device holds names a
/// reserved zone: the reset stands ahead of the frees. Where the device
/// takes the reset, it holds no address of freed memory at the probe's
/// return, and each zone it held at the reset is freed but the read
/// response's on the paths that leave it allocated. Where the device gives
/// the reset no answer, it still holds every address and the driver has
/// freed none of that memory, the read response among it.
///
/// The third answer is the device that answers no register read behind the
/// driver's write of the admin queue's address. The driver's reset reads
/// the device's state first, so it writes no second reset, and the device
/// holds the read response's address by the request it took and did not
/// answer, whatever the driver writes to the address register behind that.
/// The driver has freed nothing the device holds there either.
///
/// Under each answer the probe returns the path's own error.
///
/// A driver that writes no reset on a path, or frees ahead of the reset,
/// reads as freed addresses the device holds. One that frees behind a reset
/// that got no answer reads so where the reset is refused. One that resets
/// behind the free of the read response has no buffer for the reset's
/// register reads. One that frees nothing behind a reset the device took
/// reads as zones still reserved at the return. One that frees the host
/// information or the debug area where its command ran into the timeout,
/// ahead of the reset, reads as a freed address the device holds: the
/// device took the command. One that frees the read response behind a
/// reset that did not complete reads as that zone freed where the device
/// holds its address by a request it did not answer, and as that zone not
/// reserved where the device gave the reset no answer.
///
/// The stand-in `deaf` takes the probe the pinned code's own way into the
/// label of `ena_device_init`, ahead of any queue. It answers no register
/// read from the start, so that function's first reset fails with `ETIME`
/// ahead of its write, the label's reset fails the same way, and the
/// function returns with nothing freed: the device holds the read
/// response's address, by its register and by the requests it took, and
/// the driver wrote no reset for the device to answer. A driver that holds
/// the rule only behind the admin queue's setup frees the read response on
/// that way, and reads as that zone freed and held.
///
/// The stand-in `old-version` takes the probe the same way into that label
/// over a device that answers: it answers every register read and states a
/// controller version the driver refuses, so the function fails at its check
/// of the version, behind its first reset and ahead of any queue. The device
/// takes the label's reset, and behind it the function frees the read
/// response; the two frees ahead of that one find a host information and
/// queues that were never set up. So the driver wrote two resets, the device
/// holds no address at the return, and the one zone it held at the reset is
/// freed. A label whose frees read through a queue that was never set up
/// ends the program on this way.
#[test]
fn a_failed_probe_frees_no_memory_whose_address_the_device_holds() {
    let out = crate::generators_tests::judged_output();
    let dir = crate::generators_tests::scratch("ena-probe");
    let binary = dir.join("probe");
    link(out, "ena_probe.o", &binary, None, &[]);
    for row in ROWS {
        for (answer, seen, taken, held, reserved) in [
            (&["2"][..], 2, 2, row.held, row.held),
            (&["1"][..], 2, 1, row.kept, 1),
            (&["2", "mute"][..], 1, 1, row.kept, 1),
        ] {
            assert_eq!(
                reading(&binary, row.stand_in, answer),
                Reading {
                    probe: row.error,
                    resets_seen: seen,
                    resets_taken: taken,
                    freed_at_a_reset: 0,
                    held_at_the_return: held,
                    freed_at_the_return: 0,
                    reserved_behind_the_reset: reserved,
                },
                "the stand-in {} with the words {answer:?}",
                row.stand_in
            );
        }
    }
    assert_eq!(
        reading(&binary, "deaf", &["2"]),
        Reading {
            probe: -62,
            resets_seen: 0,
            resets_taken: 0,
            freed_at_a_reset: 0,
            held_at_the_return: 1,
            freed_at_the_return: 0,
            reserved_behind_the_reset: 0,
        },
        "the stand-in deaf"
    );
    assert_eq!(
        reading(&binary, "old-version", &["2"]),
        Reading {
            probe: -1,
            resets_seen: 2,
            resets_taken: 2,
            freed_at_a_reset: 0,
            held_at_the_return: 0,
            freed_at_the_return: 0,
            reserved_behind_the_reset: 0,
        },
        "the stand-in old-version"
    );
    fs::remove_dir_all(&dir).unwrap();
}
