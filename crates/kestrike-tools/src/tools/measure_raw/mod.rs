//! `measure-raw` measures a cell in raw mode.
//!
//! ```sh
//! bash scripts/tool.sh measure-raw
//! ```

pub const NAME: &str = "measure-raw";

#[cfg(target_os = "linux")]
const TOGETHER_TENTHS: u64 = 9;

/// `together` refuses to rate over `most` milliseconds what ran for `least` of them, under nine tenths. Each reader of a
/// record holds it to this bound, by which `measure-raw` took it.
#[cfg(target_os = "linux")]
pub(super) fn together(what: &str, least: u64, most: u64) -> Result<(), String> {
    match u128::from(least) * 10 < u128::from(most) * u128::from(TOGETHER_TENTHS) {
        true => Err(format!(
            "one {what} counted {least} ms and another {most}, so no rate is of them together"
        )),
        false => Ok(()),
    }
}

#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod bounded;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod children;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod disk;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod image;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod inputs;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod record;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod run;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod state;

#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub use run::run;
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(super) use {
    disk::{divided, offered, processors},
    inputs::{LIMIT_MAX_S, number},
};

#[cfg(all(
    test,
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(super) use disk::made;

#[cfg(not(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let line = b"measure-raw: a raw measure runs on 64-bit Linux for x86-64 or aarch64\n";
    let _ = std::io::stderr().write_all(line);
    2
}
