//! `kind-receipt` holds a device kind's `start-form.lock` and `closure.txt` to the receipt that the
//! kind's seeding wrote.
//!
//! `check` compares the two files with the receipt. `lock` and `listing` make the same comparison and
//! then write one of the two files to standard output. `seed` writes the receipt.
//!
//! A run exits 0 where its word succeeds and 1, with one line on standard error, where the kind or its
//! receipt is refused. It exits 2 for arguments that the usage line does not admit, where `SIGXFSZ`
//! cannot be caught and on a system other than Linux, and 120 where its output cannot be written.

pub const NAME: &str = "kind-receipt";

#[cfg(target_os = "linux")]
mod receipt;
#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
const USAGE: &str = "usage: kind-receipt check KIND | kind-receipt lock KIND | kind-receipt listing KIND | kind-receipt seed KIND COMMIT LOCK-SHA256 LISTING-SHA256";

/// After receipt validation, `lock` writes `start-form.lock` to standard output; `listing` writes `closure.txt`.
#[cfg(target_os = "linux")]
pub fn run(_top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::ffi::OsStr;
    use std::io::{self, Write};
    use std::os::fd::AsFd;
    use std::path::Path;

    use crate::stream::{Unbuffered, catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    let word = |at: usize| args.get(at).and_then(|arg| arg.to_str());
    let refused = |refusal: String| (refusal, 1);
    let printed = |kind: &OsStr, kept: receipt::Kept| {
        let bytes = receipt::judged(Path::new(kind), kept).map_err(refused)?;
        Unbuffered(io::stdout().as_fd())
            .write_all(&bytes)
            .map_err(|error| (format!("standard output: {:?}", error.kind()), 120))
    };
    let judged = match (word(0), args.len()) {
        (Some("check"), 2) => Some(receipt::check(Path::new(&args[1])).map_err(refused)),
        (Some("lock"), 2) => Some(printed(&args[1], receipt::Kept::Lock)),
        (Some("listing"), 2) => Some(printed(&args[1], receipt::Kept::Listing)),
        (Some("seed"), 5) => word(2)
            .zip(word(3))
            .zip(word(4))
            .and_then(|((commit, lock), listing)| receipt::Receipt::new(commit, lock, listing))
            .map(|text| receipt::seed(Path::new(&args[1]), &text).map_err(refused)),
        _ => None,
    };
    let (line, code) = match judged {
        Some(Ok(())) => return 0,
        Some(Err((refusal, code))) => (
            format!("{NAME}: {}\n", crate::text::escaped(&refusal)),
            code,
        ),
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
