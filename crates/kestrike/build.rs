//! Records the compiler that built the crate, so the hashing audit test can
//! name the toolchain whose `RandomState` it certified, and sets
//! `cfg(kestrike_asan)` for a build under address sanitizer, whose
//! tests then include the capture-cell lifetime control that needs its
//! reports, and `cfg(kestrike_tsan)` for a build under thread sanitizer,
//! whose tests then include the gate's planted race that needs its reports.
//!
//! A dev-profile build on an aarch64 Linux host links the crate's
//! executables with the `rust-lld` of the toolchain that compiles them;
//! [`toolchain_lld`] states which builds and why.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let version = Command::new(&rustc)
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_else(|| "rustc version unavailable".to_owned());
    println!("cargo::rustc-env=KESTRIKE_RUSTC_VERSION={version}");
    println!("cargo::rerun-if-env-changed=RUSTC");
    println!("cargo::rustc-check-cfg=cfg(kestrike_asan)");
    println!("cargo::rustc-check-cfg=cfg(kestrike_tsan)");
    let sanitizers = std::env::var("CARGO_CFG_SANITIZE").unwrap_or_default();
    for sanitizer in sanitizers.split(',') {
        match sanitizer {
            "address" => println!("cargo::rustc-cfg=kestrike_asan"),
            "thread" => println!("cargo::rustc-cfg=kestrike_tsan"),
            _ => {}
        }
    }
    if sanitizers.is_empty()
        && let Some(wrappers) = toolchain_lld(&rustc)
    {
        // The driver looks for `ld.lld` in a `-B` directory before its own
        // program path, so the link needs no linker package on the host.
        println!("cargo::rustc-link-arg=-fuse-ld=lld");
        println!("cargo::rustc-link-arg=-B{wrappers}");
    }
}

/// The directory of the toolchain's `ld.lld` wrapper, for a dev-profile build
/// on an aarch64 Linux GNU host for that host, when the toolchain of `rustc`
/// ships the wrapper beside its `rust-lld`.
///
/// On this target rustc links through the C compiler driver, and the driver's
/// own linker takes seconds for an executable of hundreds of megabytes. An
/// incremental rebuild of a unit-test target links its whole executable
/// again whatever the edit changed, and `rust-lld` links the same objects
/// several times faster, on one thread as on many. The x86_64 Linux GNU
/// target of rustc links through its `rust-lld` by default, with the two
/// arguments this build passes.
///
/// A release build keeps the driver's linker, so an executable a host deploys
/// or a measurement reads links as it did. A build for another target, on
/// another host, or with a toolchain that ships no wrapper keeps it as well.
fn toolchain_lld(rustc: &OsStr) -> Option<String> {
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    let host = var("HOST");
    let on_host = var("TARGET") == host
        && var("CARGO_CFG_TARGET_ARCH") == "aarch64"
        && var("CARGO_CFG_TARGET_OS") == "linux"
        && var("CARGO_CFG_TARGET_ENV") == "gnu";
    if !on_host || var("PROFILE") != "debug" {
        return None;
    }
    let sysroot = Command::new(rustc)
        .args(["--print", "sysroot"])
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let wrappers = PathBuf::from(String::from_utf8(sysroot.stdout).ok()?.trim())
        .join("lib/rustlib")
        .join(host)
        .join("bin/gcc-ld");
    if !wrappers.join("ld.lld").is_file() {
        return None;
    }
    wrappers.into_os_string().into_string().ok()
}
