//! Each successful open of a sysfs node list incurs one close
//! attempt. `LinuxPlatform::topology` opens `/sys/devices/system/node/possible` and
//! `/sys/devices/system/node/has_memory`, reads each to its end and closes it, so a call leaves the
//! process with the descriptors it had before the call.
//!
//! The one test calls `LinuxPlatform.topology()` once, lists `/proc/self/fd`, calls it 64 more times and
//! lists `/proc/self/fd` again. Every call returns `Ok` with the masks of the first call, and the second
//! listing has as many entries as the first. Each listing counts the descriptor of its own directory
//! stream, the same one extra entry in both. No script of `storage::os::fault_tests` is installed on this
//! thread, so the real `open`, `read` and `close` run on the host's own node lists.
//!
//! `/proc/self/fd` lists the descriptors of the whole process, and the library's tests run on threads of
//! one process, where another test's open or close between the two listings changes the count. The calls
//! and both listings therefore run in a fresh child of the test executable that runs this test alone on
//! one test thread, and the test passes only when that child completes it.

use std::time::Duration;

use super::{LinuxPlatform, Platform};
use crate::exact_child;

/// Bounds the fresh child, which makes 65 calls and two listings.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// What a descriptor left open breaks.
const DESCRIPTOR_LEFT_OPEN: &str = "a successful open of a node list incurred no close: \
     LinuxPlatform::topology left a descriptor open";

/// Calls after the first one. A call that leaves both of its descriptors open adds 128 entries.
const REPEATS: usize = 64;

#[unit_fixture]
/// The open descriptors of this process, in order, with the one of the listing's own directory stream.
fn open_descriptors() -> Vec<u32> {
    let mut descriptors: Vec<u32> = std::fs::read_dir("/proc/self/fd")
        .expect("premise: /proc/self/fd lists the descriptors of this process")
        .map(|entry| {
            entry
                .expect("premise: /proc/self/fd reads to its end")
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok())
                .expect("premise: an entry of /proc/self/fd is a descriptor number")
        })
        .collect();
    descriptors.sort_unstable();
    descriptors
}

#[test]
fn topology_read_to_the_end_of_both_node_lists_leaves_no_descriptor_open() {
    exact_child::run(
        "storage::node_list_descriptor_tests::topology_read_to_the_end_of_both_node_lists_leaves_no_descriptor_open",
        CHILD_DEADLINE,
        repeated_calls_leave_the_listing_as_long_as_after_the_first,
    );
}

#[unit_fixture]
fn repeated_calls_leave_the_listing_as_long_as_after_the_first() {
    let first = LinuxPlatform
        .topology()
        .expect("premise: the host's node lists read and parse");
    let after_first = open_descriptors();
    assert!(
        !after_first.is_empty(),
        "premise: the listing holds at least its own directory stream"
    );

    let mut calls = Vec::with_capacity(REPEATS);
    for _ in 0..REPEATS {
        calls.push(LinuxPlatform.topology());
    }
    let after_last = open_descriptors();

    assert_eq!(
        after_last.len(),
        after_first.len(),
        "{DESCRIPTOR_LEFT_OPEN}: after the first call {after_first:?}, after {REPEATS} more {after_last:?}"
    );
    for (index, call) in calls.iter().enumerate() {
        let topology = call
            .as_ref()
            .unwrap_or_else(|code| panic!("repeat {index} of topology failed: {code:?}"));
        assert_eq!(
            (topology.possible, topology.has_memory),
            (first.possible, first.has_memory),
            "repeat {index} of topology read other node lists than the first call"
        );
    }
}
