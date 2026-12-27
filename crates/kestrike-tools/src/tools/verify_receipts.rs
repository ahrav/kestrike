//! [`run`] serves the receipt verifier's commands `admit`, `receipt`, `credit`, `aggregate`,
//! `gate` and `row` for the checkout at `top`.

pub const NAME: &str = "verify-receipts";

pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    let environ: crate::environ::Environ = std::env::vars_os().collect();
    crate::verify_receipts::serve(
        top,
        args,
        &environ,
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    )
}
