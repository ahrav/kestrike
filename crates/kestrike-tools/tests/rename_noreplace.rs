//! `rename-noreplace` invokes `renameat2` by number through the C library's imported `syscall`
//! symbol.
#![cfg(all(
    target_os = "linux",
    target_env = "gnu",
    not(target_feature = "crt-static")
))]

use std::process::{Command, Stdio};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// `imports` returns the unversioned names of undefined symbols in the binary's `.dynsym`
/// table.
///
/// # Panics
///
/// `imports` panics where `readelf` fails to start, runs past 60 seconds, exits with a status
/// other than 0, writes a listing outside UTF-8 or lists no `.dynsym` table.
fn imports() -> Vec<String> {
    let output = Command::new("timeout")
        .args(["-k", "5", "60", "readelf", "--dyn-syms", "--wide", BINARY])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .expect("readelf starts under timeout");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{:?}: {errors}", output.status);
    let listing = String::from_utf8(output.stdout).expect("the listing is UTF-8");
    assert!(
        listing.contains("Symbol table '.dynsym' contains "),
        "{listing}"
    );
    listing
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            match fields.as_slice() {
                [_, _, _, _, _, _, "UND", name, ..] => name.split('@').next().map(str::to_owned),
                _ => None,
            }
        })
        .collect()
}

#[test]
fn the_tools_binary_imports_syscall_and_no_renameat2_of_the_c_library() {
    let imports = imports();
    assert!(
        imports.iter().any(|name| name == "syscall"),
        "the table lists the wrapper the rename calls: {imports:?}"
    );
    assert!(
        !imports.iter().any(|name| name == "renameat2"),
        "the binary imports renameat2 of the C library: {imports:?}"
    );
}
