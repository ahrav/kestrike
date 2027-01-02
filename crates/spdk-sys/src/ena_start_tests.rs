//! After a failed ENA start, the port's stop returns each posted buffer to the
//! receive pool.
//!
//! The crate compiles this module only where the linked driver defines the
//! start's mark, under `cfg(spdk_sys_ena_start_marked)`.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::string::String;

use crate::registry_tests::link;

/// `native/ena_probe.c` reports one start attempt and the subsequent stop.
#[derive(Debug, PartialEq, Eq)]
struct Reading {
    probe: i32,
    start: i32,
    rings_held: u32,
    rings_freed: u32,
    buffers_held: u32,
    buffers_out: u32,
    zones_kept: i32,
    stop: i32,
    zones_kept_behind_the_stop: i32,
    buffers_out_behind_the_stop: u32,
    rings_kept_behind_the_close: u32,
}

fn reading(binary: &Path, word: &str) -> Reading {
    let run = Command::new(binary).args([word, "1"]).output().unwrap();
    let printed = String::from_utf8(run.stdout).unwrap();
    assert!(
        run.status.success(),
        "{word}: {:?}: {printed}{}",
        run.status,
        String::from_utf8_lossy(&run.stderr)
    );
    let number = |name: &str| -> &str {
        printed
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
            .unwrap_or_else(|| std::panic!("{word}: no line `{name}` in {printed}"))
    };
    Reading {
        probe: number("probe").parse().unwrap(),
        start: number("start").parse().unwrap(),
        rings_held: number("rings-held").parse().unwrap(),
        rings_freed: number("rings-freed").parse().unwrap(),
        buffers_held: number("buffers-held").parse().unwrap(),
        buffers_out: number("buffers-out").parse().unwrap(),
        zones_kept: number("zones-kept").parse().unwrap(),
        stop: number("stop").parse().unwrap(),
        zones_kept_behind_the_stop: number("zones-kept-behind-the-stop").parse().unwrap(),
        buffers_out_behind_the_stop: number("buffers-out-behind-the-stop").parse().unwrap(),
        rings_kept_behind_the_close: number("rings-kept-behind-the-close").parse().unwrap(),
    }
}

struct Row {
    word: &'static str,
    script: &'static str,
    error: i32,
    rings_held: u32,
    zones_kept: i32,
    buffers_held: u32,
}

const ETIME: i32 = 62;
const ENOMEM: i32 = 12;

/// The driver posts one buffer fewer than the receive ring's 256 descriptors.
const POSTED: u32 = 255;

const ROWS: [Row; 4] = [
    Row {
        word: "start-silent-cq",
        script: "the create of the transmit completion queue runs into its timeout: the device \
                 holds the receive queue's two rings and the transmit completion ring, and the \
                 driver keeps the transmit submission ring it reserved ahead of that create",
        error: -ETIME,
        rings_held: 3,
        zones_kept: 4,
        buffers_held: POSTED,
    },
    Row {
        word: "start-silent-sq",
        script: "the create of the transmit submission queue runs into its timeout: the device \
                 holds all four rings",
        error: -ETIME,
        rings_held: 4,
        zones_kept: 4,
        buffers_held: POSTED,
    },
    Row {
        word: "start-refused",
        script: "the device refuses the create of the transmit completion queue and completes \
                 both deletes of the receive queue with success: the device holds nothing",
        error: -ENOMEM,
        rings_held: 0,
        zones_kept: 0,
        buffers_held: 0,
    },
    Row {
        word: "start-refused-deletes",
        script: "the device refuses the create of the transmit completion queue and both \
                 deletes of the receive queue: the device holds that queue's two rings",
        error: -ENOMEM,
        rings_held: 2,
        zones_kept: 2,
        buffers_held: POSTED,
    },
];

/// On each row the start returns its error, each ring the device holds names
/// a reserved zone, and the buffers out of the pool are the buffers the
/// device holds. The port's stop returns the posted buffers to the receive pool.
#[test]
fn a_failed_start_keeps_what_the_device_may_hold_until_the_stop() {
    let out = crate::generators_tests::judged_output();
    let dir = crate::generators_tests::scratch("ena-start");
    let binary = dir.join("probe");
    link(out, "ena_probe.o", &binary, None, &[]);
    for row in ROWS {
        assert_eq!(
            reading(&binary, row.word),
            Reading {
                probe: 0,
                start: row.error,
                rings_held: row.rings_held,
                rings_freed: 0,
                buffers_held: row.buffers_held,
                buffers_out: row.buffers_held,
                zones_kept: row.zones_kept,
                stop: 0,
                zones_kept_behind_the_stop: row.zones_kept,
                buffers_out_behind_the_stop: 0,
                rings_kept_behind_the_close: 0,
            },
            "the word {}: {}",
            row.word,
            row.script
        );
    }
    fs::remove_dir_all(&dir).unwrap();
}
