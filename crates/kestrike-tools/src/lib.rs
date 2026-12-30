//! The repository's tools, each a module under `tools`, and the library modules they share.
//!
//! The binary starts a tool as `kestrike-tools <top> <tool> <arguments>`; `top` is the checkout's top
//! level, from which a tool reads its inputs.

#[cfg(target_os = "linux")]
pub mod acceptance;
pub mod args;
#[cfg(target_os = "linux")]
pub mod bounded_start;
pub mod chaos_contract;
#[cfg(target_os = "linux")]
pub mod chaos_harness;
pub mod chaos_judges;
#[cfg(target_os = "linux")]
pub mod chaos_replay;
pub mod classes;
pub mod classify_atomics;
pub mod control_text;
pub mod cpuinfo;
pub mod decimal;
pub mod environ;
#[cfg(target_os = "linux")]
pub mod fis_controller;
pub mod fixtures;
#[cfg(target_os = "linux")]
pub mod gameday;
pub mod genmc;
pub mod git;
#[cfg(target_os = "linux")]
pub mod guest_binder;
#[cfg(target_os = "linux")]
pub mod hardware_host;
pub mod hardware_lane;
#[cfg(target_os = "linux")]
pub mod hardware_run;
#[cfg(test)]
mod heap;
#[cfg(target_os = "linux")]
pub mod hit_gate;
pub mod hook;
#[cfg(target_os = "linux")]
pub mod host_stop;
#[cfg(target_os = "linux")]
pub mod host_stop_controller;
pub mod install_digest;
pub mod json;
#[cfg(target_os = "linux")]
pub mod judge_quint;
pub mod judge_tlc;
pub mod judges;
#[cfg(target_os = "linux")]
pub mod kani;
pub mod links;
pub mod measure;
#[cfg(target_os = "linux")]
pub mod measurement_frame;
#[cfg(target_os = "linux")]
pub mod natural;
pub mod normal;
pub mod orderings;
pub mod ownership;
pub mod paths;
#[cfg(target_os = "linux")]
pub mod peak_rss;
#[cfg(target_os = "linux")]
pub mod plants;
#[cfg(target_os = "linux")]
pub mod plants_due;
#[cfg(target_os = "linux")]
pub mod process;
#[cfg(all(test, target_os = "linux"))]
#[path = "../tests/process_support/mod.rs"]
mod process_support;
pub mod production_text;
pub mod python;
pub mod python_errors;
pub mod qualified_envelope;
pub mod quint_check;
#[cfg(target_os = "linux")]
pub mod rc11;
#[cfg(target_os = "linux")]
pub mod readiness;
#[cfg(target_os = "linux")]
pub mod recovery_packages;
pub mod red_green;
pub mod research_artifacts;
#[cfg(test)]
mod restart;
pub mod rust_text;
pub mod rust_tokens;
#[cfg(target_os = "linux")]
pub mod scan_barriers;
#[cfg(target_os = "linux")]
pub mod scan_tag_compare;
pub mod selector;
pub mod shell;
#[cfg(target_os = "linux")]
pub mod sizing_worksheet;
#[cfg(test)]
#[path = "../tests/stand_in/mod.rs"]
mod stand_in;
#[cfg(all(
    test,
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod storage {
    pub(crate) enum AttachShape {}

    impl AttachShape {
        pub(crate) const NVME_OWNERS: u8 = 8;
    }
}
pub mod stream;
#[cfg(target_os = "linux")]
pub mod temp_dir;
#[cfg(target_os = "linux")]
pub mod test_run;
pub mod text;
pub mod tla_check;
pub mod tools;
pub mod verify_receipts;
pub mod verus;
