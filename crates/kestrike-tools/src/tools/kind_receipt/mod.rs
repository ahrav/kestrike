pub const NAME: &str = "kind-receipt";

#[cfg(target_os = "linux")]
mod receipt;
#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
const USAGE: &str =
    "usage: kind-receipt check KIND | kind-receipt seed KIND COMMIT LOCK-SHA256 LISTING-SHA256";

/// `run` returns 0 when `check` or `seed` succeeds, 1 after one line on standard error for a
/// refusal, 2 after the usage line for invalid arguments, and 120 if writing either line to
/// standard error fails.
#[cfg(target_os = "linux")]
pub fn run(_top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;
    use std::path::Path;

    use crate::stream::emit;

    let word = |at: usize| args.get(at).and_then(|arg| arg.to_str());
    let judged = match (word(0), args.len()) {
        (Some("check"), 2) => Some(receipt::check(Path::new(&args[1]))),
        (Some("seed"), 5) => word(2)
            .zip(word(3))
            .zip(word(4))
            .and_then(|((commit, lock), listing)| receipt::Receipt::new(commit, lock, listing))
            .map(|text| receipt::seed(Path::new(&args[1]), &text)),
        _ => None,
    };
    let (line, code) = match judged {
        Some(Ok(())) => return 0,
        Some(Err(refusal)) => (format!("{NAME}: {refusal}\n"), 1),
        None => (format!("{USAGE}\n"), 2),
    };
    emit(io::stderr().as_fd(), &line).map_or(120, |()| code)
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"kind-receipt: error: the run needs Linux\n");
    2
}
