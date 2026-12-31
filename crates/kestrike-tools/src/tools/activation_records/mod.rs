#![doc = include_str!("help.md")]
#![doc = include_str!("form.md")]

pub const NAME: &str = "activation-records";

#[cfg(target_os = "linux")]
mod check;
#[cfg(target_os = "linux")]
mod command;
#[cfg(target_os = "linux")]
mod form;
#[cfg(target_os = "linux")]
mod operator;
#[cfg(target_os = "linux")]
mod record;
#[cfg(target_os = "linux")]
mod revisions;
#[cfg(target_os = "linux")]
mod runbook;

#[cfg(target_os = "linux")]
pub use {
    check::PATH,
    command::run,
    runbook::{MARK, Opened, Runbook, Step, field_span, read as read_runbook, step_span},
};

/// `run` refuses the check on a host other than Linux, where the readiness module that names the
/// runbook's header row is built. It returns 2 once its line is written and 120 where the write
/// fails, in place of an end by the signal SIGXFSZ where the file size limit refuses the write:
/// it catches that signal for the whole process and leaves it caught, or where it cannot,
/// blocks it in the calling thread, and where it can do neither it writes nothing and returns
/// 120.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use crate::stream::{block_file_size_signal, catch_file_size_signal};
    use std::io::Write;
    if catch_file_size_signal().is_err() && block_file_size_signal().is_err() {
        return 120;
    }
    let line = std::io::stderr().write_all(b"activation-records: error: the check needs Linux\n");
    if line.is_err() { 120 } else { 2 }
}
