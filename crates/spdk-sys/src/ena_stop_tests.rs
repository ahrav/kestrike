//! `native/ena_probe.c` starts a port over its stand-in device, stops it and closes it.

use std::path::Path;
use std::process::Command;
use std::string::String;
use std::{format, fs};

use crate::generators_tests::scratch;
use crate::registry_tests::link;

fn printed(word: &str) -> String {
    let out = Path::new(env!("OUT_DIR"));
    let dir = scratch(&format!("ena-{word}"));
    let binary = dir.join("probe");
    link(out, "ena_probe.o", &binary, None, &[]);
    let run = Command::new(&binary).args([word, "2"]).output().unwrap();
    let error = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{word}: {:?}: {error}", run.status);
    fs::remove_dir_all(&dir).unwrap();
    String::from_utf8(run.stdout).unwrap()
}

#[test]
fn a_stop_and_a_close_leave_the_device_the_addresses_of_freed_queues() {
    let lines = "start: 0\nstop: 0\nrings-behind-the-stop: 0\nrings-freed-behind-the-stop: 0\nrings-given-to-a-neighbour: 0\n\
                 event-queue-ahead-of-the-close: 1\n\
                 close: 0\nheld-behind-the-close: 5\nfreed-behind-the-close: 5\n";
    assert_eq!(printed("start-stop-close"), lines);
}

#[test]
fn a_reset_through_the_port_s_registers_ends_every_address_ahead_of_the_close() {
    let lines = "start: 0\nstop: 0\nrings-behind-the-stop: 0\nrings-freed-behind-the-stop: 0\nrings-given-to-a-neighbour: 0\n\
                 event-queue-ahead-of-the-close: 0\n\
                 close: 0\nheld-behind-the-close: 0\nfreed-behind-the-close: 0\n";
    assert_eq!(printed("start-stop-reset-close"), lines);
}

#[test]
fn a_page_that_the_library_maps_is_marked_as_one_it_never_frees() {
    let lines = "page-0-kept: 1\npage-1-kept: 1\npage-2-kept: 0\n";
    assert_eq!(printed("kept-pages"), lines);
}

#[test]
fn the_receive_completions_found_by_name_are_the_ring_the_driver_gave_the_device() {
    let lines = "start: 0\nreceive-completions-found: 1\nof-another-length: 0\nof-another-port: 0\n\
                 stop: 0\nbehind-the-stop: 0\n";
    assert_eq!(printed("start-stop-rings"), lines);
}

#[cfg(spdk_sys_ena_start_marked)]
#[test]
fn a_stop_whose_deletes_the_device_refused_or_left_unanswered_keeps_each_ring_until_the_close() {
    let lines = "start: 0\nstop: 0\nrings-behind-the-stop: 4\nrings-freed-behind-the-stop: 0\nrings-given-to-a-neighbour: 0\n\
                 event-queue-ahead-of-the-close: 0\n\
                 close: 0\nheld-behind-the-close: 0\nfreed-behind-the-close: 0\n";
    for word in ["start-stop-refused-deletes", "start-stop-silent-deletes"] {
        assert_eq!(printed(word), lines, "{word}");
    }
}
