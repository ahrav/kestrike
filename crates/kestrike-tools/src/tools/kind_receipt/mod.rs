pub const NAME: &str = "kind-receipt";

#[cfg(target_os = "linux")]
mod receipt;
#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
const USAGE: &str = "usage: kind-receipt check KIND [LOCK-SHA256 LISTING-SHA256] | kind-receipt seed KIND COMMIT LOCK-SHA256 LISTING-SHA256";

/// `run` catches SIGXFSZ ahead of its first write. It returns 0 when `check` or `seed` succeeds, 1
/// after one line on standard error for a refusal, 2 after the usage line for invalid arguments, and
/// 120 if writing either line to standard error fails. With both digest arguments, `check` requires
/// the SHA-256 digests of the bytes it reads from `start-form.lock` and `closure.txt` to match the
/// arguments in that order. Where SIGXFSZ cannot be caught, `run` writes
/// one line on standard error and returns 2, or 120 where that write returns an error; SIGXFSZ then
/// keeps the action the process started with, so that write past the soft file size limit can end
/// the process by the signal.
#[cfg(target_os = "linux")]
pub fn run(_top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;
    use std::path::Path;

    use crate::stream::{catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    let word = |at: usize| args.get(at).and_then(|arg| arg.to_str());
    let judged = match (word(0), args.len()) {
        (Some("check"), 2) => Some(receipt::check(Path::new(&args[1]))),
        (Some("check"), 4) => word(2)
            .zip(word(3))
            .and_then(|(lock, listing)| receipt::Held::new(lock, listing))
            .map(|held| receipt::check_held(Path::new(&args[1]), &held)),
        (Some("seed"), 5) => word(2)
            .zip(word(3))
            .zip(word(4))
            .and_then(|((commit, lock), listing)| receipt::Receipt::new(commit, lock, listing))
            .map(|text| receipt::seed(Path::new(&args[1]), &text)),
        _ => None,
    };
    let (line, code) = match judged {
        Some(Ok(())) => return 0,
        Some(Err(refusal)) => (format!("{NAME}: {}\n", crate::text::escaped(&refusal)), 1),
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
