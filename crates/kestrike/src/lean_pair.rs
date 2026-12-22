//! Research target of bet 21 of the outside seat outside-explore-hit-ns; kept on no branch.
//!
//! The crate's module tree under `cfg(test)` without the test harness, as `worker.rs` compiles it, with a
//! `main` that runs the loop of the research case `pairprof13` and nothing else. No test function of the
//! tree compiles here, so the executable holds what that loop reaches.

#![allow(
    dead_code,
    unused_imports,
    unused_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the target compiles the fixtures of the tree's unit tests without those tests"
)]

::core::include!("mod.rs");

fn main() {
    crate::storage::device::spdk::arm34::shadow_init();
    run();
    crate::storage::device::spdk::arm34::shadow_report();
}

fn run() {
    if std::env::var_os("GETS64").is_some() {
        return crate::net::host_pair_tests::hit_gate::pairprof64_loop();
    }
    if let Some(conf) = crate::net::arm52::conf() {
        return crate::net::host_pair_tests::hit_gate::pairprof52_cores(conf);
    }
    if std::env::var_os("CLIENTS50").is_some() {
        return crate::net::host_pair_tests::hit_gate::pairprof50_loop();
    }
    if std::env::var_os("MODES49").is_some() {
        return crate::net::host_pair_tests::hit_gate::pairprof49_loop();
    }
    if let Some(conf) = crate::net::arm47::conf() {
        return crate::net::host_pair_tests::hit_gate::pairprof47_cores(conf);
    }
    if std::env::var_os("GAPKERN").is_some() {
        return crate::net::arm26::gapkern();
    }
    if let Ok(path) = std::env::var("PAIRPROF_CLIENT") {
        return crate::net::host_pair_tests::hit_gate::pairprof23_client(&path);
    }
    match std::env::var("PAIRPROF_REPLAY") {
        Ok(path) => crate::net::host_pair_tests::hit_gate::pairprof22_replay(&path),
        Err(_) => crate::net::host_pair_tests::hit_gate::pairprof13_loop(),
    }
}
