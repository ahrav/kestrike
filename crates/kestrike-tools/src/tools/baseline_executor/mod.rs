//! The tool `baseline-executor` builds the executor that the baseline of a device kind is measured
//! with: the kind's start commit as a worktree of the checkout, the kind's module of `HEAD` laid over
//! it, one release build of the library's test target at the shipped install tick, and the built
//! executable published as a copy under a name that holds both commits. A pass prints one line, the
//! copy's path, its SHA-256, the codegen unit count the build's line shows and the compiler's version.
//! The recipe of the kind, in the measurement cell's directory, states what the tool holds and what
//! it leaves to its caller.
//!
//! Three of its modules serve the tool `start-form-overlays` as well, which compiles each start
//! form of the tree and publishes nothing: the lay (`overlay`), the children's environment with
//! its refusals (`environment`) and the hook that ends a build with the tool (`compiled`).
//!
//! The tool exits 0 behind that line, 1 behind one line `baseline-executor: ` and a refusal on
//! standard error, 2 behind its usage line, and 120 where a standard stream takes no line.

pub const NAME: &str = "baseline-executor";

#[cfg(target_os = "linux")]
pub(crate) mod compiled;
#[cfg(target_os = "linux")]
pub(crate) mod environment;
#[cfg(target_os = "linux")]
mod executor;
#[cfg(target_os = "linux")]
mod kind;
#[cfg(target_os = "linux")]
pub(crate) mod overlay;
#[cfg(target_os = "linux")]
mod published;
#[cfg(target_os = "linux")]
mod repository;
#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
const USAGE: &str = "usage: baseline-executor KIND TREE INTO";

/// `run` builds the baseline's executor of the kind `KIND` names, `io2` alone, with `TREE` as the
/// start tree and `INTO` as the directory that receives the copy, in the checkout at `top`.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::environ::Environ;
    use crate::stream::{Unbuffered, catch_file_size_signal, emit};

    if let Err(error) = catch_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
    }
    let named = match args {
        [kind, tree, into] => kind::named(kind).map(|kind| (kind, tree, into)),
        _ => None,
    };
    let Some((kind, tree, into)) = named else {
        return emit(io::stderr().as_fd(), &format!("{USAGE}\n")).map_or(120, |()| 2);
    };
    let caller: Environ = std::env::vars_os().collect();
    let run = executor::Run {
        kind,
        top,
        tree,
        into,
        caller: &caller,
        image: std::ffi::OsStr::new("/proc/self/exe"),
    };
    match executor::built(&run, &mut Unbuffered(io::stderr().as_fd())) {
        Ok(line) => emit(io::stdout().as_fd(), &format!("{line}\n")).map_or(120, |()| 0),
        Err(refusal) => {
            let line = format!("{NAME}: {}\n", crate::text::escaped(&refusal));
            emit(io::stderr().as_fd(), &line).map_or(120, |()| 1)
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"baseline-executor: error: the run needs Linux\n");
    2
}
