//! [`run`] serves the aggregate's two children, `read-artifact` and `judge-lane`, for the
//! checkout at `top`. The `verify-receipts` aggregate starts them from this image as
//! `verify-receipts-child`, so the five `verify-receipts` commands reject both child names.

pub const NAME: &str = "verify-receipts-child";

pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    #[cfg(target_os = "linux")]
    if crate::verify_receipts::is_child(args) {
        return crate::verify_receipts::child(top, args, &mut std::io::stdout().lock());
    }
    let _ = top;
    eprintln!("{NAME}: the first word names no child of the aggregate: {args:?}");
    2
}
