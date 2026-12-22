//! Gives the unit-test targets what the cache crate's build script gives its
//! own targets, and the cache crate's directory as their manifest directory.
//!
//! The targets compile the cache crate's module tree, whose tests name
//! `CARGO_MANIFEST_DIR` at compile time for the files of that crate. Cargo
//! sets the variable to this package's directory, so the script sets it
//! again for the compiler, to `../kestrike` resolved from this directory. A
//! test process still starts in this package's directory and reads this
//! package's directory from its environment.
//!
//! The compiler's version and the two sanitizer cfgs are the cache crate's
//! lines: `KESTRIKE_RUSTC_VERSION` for the hashing audit test, `cfg(kestrike_asan)`
//! under address sanitizer and `cfg(kestrike_tsan)` under thread sanitizer.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let here = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo names the manifest directory"),
    );
    let kernel = here
        .parent()
        .expect("the package stands under `crates`")
        .join("kestrike");
    let kernel = kernel
        .to_str()
        .expect("the cache crate's directory is UTF-8");
    println!("cargo::rustc-env=CARGO_MANIFEST_DIR={kernel}");
    println!("cargo::rerun-if-changed=build.rs");

    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let version = Command::new(rustc)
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
}
