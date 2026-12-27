use std::panic::{AssertUnwindSafe, catch_unwind};

use super::{Answer, at_open, requested, restart_request, transfer_request, warm};
use crate::host::recover_tests::Identity;
use crate::host::serve::loop_tests::{staged_over_on, staged_restart_as_on};
use crate::host::{Exit, Rerun};
use crate::storage::Storage;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{storage, storage_changed};

type Make = fn() -> Storage<TestPlatform>;

fn fits() -> Storage<TestPlatform> {
    storage(1)
}

fn read_commands_at_the_depth() -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.read_commands = 8)
}

fn chunk_that_divides_no_buffer() -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.record.chunk_len = 12288)
}

/// `STARTS` pairs each storage factory with `None` when bring-up reaches `Live` or with an expected panic
/// substring when volume attach fails.
const STARTS: [(Make, Option<&str>); 3] = [
    (fits, None),
    (
        read_commands_at_the_depth,
        Some("Fault(\"volume attach: ReadCommandsOutOfRange"),
    ),
    (
        chunk_that_divides_no_buffer,
        Some("Fault(\"volume attach: ChunkLenNotDividingBuffer"),
    ),
];

fn started(start: impl FnOnce()) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(start)).map_err(|payload| {
        let text = (payload.downcast_ref::<String>().map(String::as_str))
            .or_else(|| payload.downcast_ref::<&str>().copied());
        text.unwrap_or("a panic with no text").to_owned()
    })
}

fn judged(ended: Result<(), String>, fault: Option<&str>) {
    match fault {
        None => assert_eq!(ended, Ok(())),
        Some(text) => {
            let ended = ended.expect_err("the start reached Live");
            assert!(ended.contains(text), "{ended}");
        }
    }
}

#[test]
fn a_planned_restart_stops_its_tenure_and_the_next_start_ends_by_its_own_attach() {
    for (make, fault) in STARTS {
        let left = requested(
            (warm(), restart_request, at_open),
            Answer::Commit,
            super::super::roll_tests::deadline(),
            |_| {},
        );
        assert_eq!(left.exit, Exit::Rerun(Rerun::Planned));
        let volume = left.volume.clone();
        let ended = started(|| staged_over_on(volume, left.registry.clone(), make, |_| ()));
        judged(ended, fault);
    }
}

#[test]
fn a_handoff_stops_its_source_and_the_target_s_start_ends_by_its_own_attach() {
    for (make, fault) in STARTS {
        let left = requested(
            (warm(), transfer_request, at_open),
            Answer::Commit,
            super::super::roll_tests::deadline(),
            |_| {},
        );
        assert_eq!(left.exit, Exit::Stopped);
        let volume = (left.volume.clone(), left.registry.clone());
        let ended = started(|| staged_restart_as_on(Identity::standby(), volume, make, |_| ()));
        judged(ended, fault);
    }
}
