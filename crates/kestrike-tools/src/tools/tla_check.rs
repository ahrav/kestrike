pub const NAME: &str = "tla-check";

pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    if let Some(code) = crate::tla_check::documents::run(top, args) {
        return code;
    }
    #[cfg(target_os = "linux")]
    {
        crate::tla_check::command::run(top, args)
    }
    #[cfg(not(target_os = "linux"))]
    {
        use std::io::Write;
        match std::io::stderr().write_all(b"tla-check: error: the run needs Linux\n") {
            Ok(()) => 2,
            Err(_) => 120,
        }
    }
}
