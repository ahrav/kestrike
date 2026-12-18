pub const NAME: &str = "measure-symbols";

#[cfg(target_os = "linux")]
mod check;
#[cfg(target_os = "linux")]
mod mangled;
#[cfg(target_os = "linux")]
mod table;
#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
pub use check::run;

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"measure-symbols: error: the check needs Linux\n");
    2
}
