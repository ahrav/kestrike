//! The starter of the tool trusts the checkout, the Kani home, the `cargo-kani` path and the
//! evidence directory it names, which the commands read, start, hash and write by name.

pub const NAME: &str = "judge-kani";

pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    crate::kani::command::run(top, args)
}
