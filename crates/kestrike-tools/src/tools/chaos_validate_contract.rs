//! `run` checks the chaos contract with the arguments and the environment the process is given.

pub const NAME: &str = "chaos-validate-contract";

pub fn run(_top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;

    let environ: crate::environ::Environ = std::env::vars_os().collect();
    crate::chaos_contract::entry::run(
        NAME,
        args,
        &environ,
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    )
}
