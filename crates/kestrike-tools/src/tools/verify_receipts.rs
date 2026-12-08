//! [`run`] serves the receipt verifier's commands `admit`, `receipt`, `credit`, `aggregate` and
//! `gate` for the checkout at `top`, and the aggregate's two children, which the aggregate starts
//! from this image with their internal words.

pub const NAME: &str = "verify-receipts";

pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    #[cfg(target_os = "linux")]
    if crate::verify_receipts::is_child(args) {
        return crate::verify_receipts::child(top, args, &mut std::io::stdout().lock());
    }
    let environ: crate::environ::Environ = std::env::vars_os().collect();
    crate::verify_receipts::serve(
        top,
        args,
        &environ,
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    )
}
