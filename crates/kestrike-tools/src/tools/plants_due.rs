//! [`run`] prints which plants a change makes due, for the plant lane's `plants-due` command.

pub const NAME: &str = "plants-due";

pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    crate::plants_due::run(top, args)
}
