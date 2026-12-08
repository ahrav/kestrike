#![cfg(target_os = "linux")]

use crate::rust_lane::{Lane, cancelled_workflow_pins};

#[test]
fn cancelled_miri_step_leaves_no_process() {
    let pins = cancelled_workflow_pins(&Lane::new(), "miri");
    assert!(
        pins.contains("miri 0.1.0 (stub); MIRIFLAGS=-Zmiri-seed=0 -Zmiri-permissive-provenance"),
        "{pins}"
    );
}

#[test]
fn cancelled_sweep_step_leaves_no_process() {
    let pins = cancelled_workflow_pins(&Lane::new(), "sweep");
    assert!(
        pins.contains("MIRIFLAGS=-Zmiri-many-seeds=0..64 -Zmiri-permissive-provenance -Zthreads=1"),
        "{pins}"
    );
}
