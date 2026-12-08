#![cfg(target_os = "linux")]
//! The verifier's starts run against the built tools binary: its tool `bounded-start` supervises
//! `hit-gate -h`, which writes help to standard output and exits 0 when it stays within the
//! limit.

use std::ffi::OsString;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use kestrike_tools::verify_receipts::{Limit, Starts};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

const MINUTE: NonZeroU32 = NonZeroU32::new(60).unwrap();

fn starts() -> Starts {
    let top: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves");
    Starts::of(Path::new(BINARY), &top)
}

fn help() -> [OsString; 1] {
    [OsString::from("-h")]
}

#[test]
fn the_supervisor_passes_on_the_output_of_a_tool_that_ends_inside_its_limit() {
    let printed = starts()
        .output("hit-gate", &help(), Limit::new(MINUTE, 1 << 20), &[])
        .expect("the help ends at exit 0");
    let text = String::from_utf8(printed).expect("the help is UTF-8");
    assert!(text.starts_with("usage: hit-gate "), "{text}");
}

#[test]
fn the_supervisor_s_stop_at_the_limit_s_bytes_is_a_crash_with_its_reason() {
    let crash = starts()
        .run("hit-gate", &help(), Limit::new(MINUTE, 16), &[])
        .expect_err("the help holds more than 16 bytes");
    assert_eq!(
        crash.to_string(),
        "hit-gate -h was stopped: standard output passed 16 bytes"
    );
}

#[test]
fn the_supervisor_s_refusal_to_start_itself_is_a_crash_with_its_reason() {
    let crash = starts()
        .run("bounded-start", &[], Limit::new(MINUTE, 16), &[])
        .expect_err("the supervisor starts no supervisor");
    assert_eq!(
        crash.to_string(),
        "bounded-start was stopped: the tool bounded-start would start itself"
    );
}
