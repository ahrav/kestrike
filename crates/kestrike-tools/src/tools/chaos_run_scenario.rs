//! `run` runs one chaos scenario, or its dry run, through the chaos harness, which starts each judge
//! as a tool of this binary.

pub const NAME: &str = "chaos-run-scenario";

#[cfg(target_os = "linux")]
pub use harness::run;

#[cfg(target_os = "linux")]
mod harness {
    use std::ffi::OsString;
    use std::io;
    use std::os::fd::AsFd as _;
    use std::path::Path;

    use super::NAME;
    use crate::chaos_harness::closed_at_start;
    use crate::chaos_harness::run::{Streams, run_scenario_on};
    use crate::chaos_harness::{Judge, Start};
    use crate::judges;
    use crate::process::ignore_file_size_signal;
    use crate::stream::emit;

    /// `terminal` asks the terminal on descriptor 1 for its window size and gives its columns, or
    /// `None` where the descriptor is no terminal.
    fn terminal() -> Option<u16> {
        let mut size = libc::winsize {
            ws_row: 0,
            ws_col: 0,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: `TIOCGWINSZ` writes one `winsize` through the pointer, which names `size` for
        // the length of the call.
        let answered = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &raw mut size) };
        (answered == 0).then_some(size.ws_col)
    }

    /// `run` ignores SIGXFSZ, as the script's interpreter does, so a write past the soft file size
    /// limit fails with `EFBIG`, and sets the codec of the locale the environment names, in which
    /// the harness reads names and words a failed flush. The harness starts each campaign command and each judge with the
    /// signal at its default action, and each judge as `/proc/self/exe` with the resolved `top` and
    /// the judge tool's name. The usage and the help wrap for the terminal on standard output
    /// when `COLUMNS` is unset or fails to specify a positive integer. `run` passes the harness
    /// the startup closure status of standard output and standard error separately.
    pub fn run(top: &Path, args: &[OsString]) -> u8 {
        let refused = |line: String| emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
        if let Err(error) = ignore_file_size_signal() {
            return refused(format!("{NAME}: SIGXFSZ cannot be ignored: {error}\n"));
        }
        let top = match top.canonicalize() {
            Ok(top) => top,
            Err(error) => {
                return refused(format!(
                    "{NAME}: cannot resolve the top or this program: {error}\n"
                ));
            }
        };
        let program = OsString::from("/proc/self/exe");
        let library = |name: &str| judges::digest(name).expect("the build hashes the library");
        let judged = library("chaos_judges");
        let judges: Vec<Judge<'_>> = crate::chaos_contract::tools::judge_tools()
            .map(|tool| Judge {
                tool,
                digest: judged,
            })
            .collect();
        let program = [program, top.clone().into_os_string()];
        let start = Start {
            top: &top,
            tool: NAME,
            digest: library("chaos_harness"),
            judges: &judges,
            program: &program,
        };
        let environ: crate::environ::Environ = std::env::vars_os().collect();
        match crate::chaos_contract::locale::of_environment() {
            Ok(Some(codec)) => crate::chaos_contract::locale::set(codec),
            Ok(None) => {}
            Err(unknown) => {
                return refused(format!(
                    "{NAME}: the harness holds no codec for the locale's codeset {}\n",
                    unknown.0
                ));
            }
        }
        let streams = Streams {
            terminal: terminal(),
            output_closed: closed_at_start(1),
            error_closed: closed_at_start(2),
        };
        // SAFETY: descriptors 1 and 2 are open for the life of the process, the Rust runtime
        // having opened each closed one on the null device, and `ManuallyDrop` keeps both open
        // at return. A write to a read-only descriptor returns `EBADF`.
        let (mut out, mut err) = unsafe {
            use std::os::fd::FromRawFd as _;
            (
                std::mem::ManuallyDrop::new(std::fs::File::from_raw_fd(1)),
                std::mem::ManuallyDrop::new(std::fs::File::from_raw_fd(2)),
            )
        };
        run_scenario_on(&start, args, &environ, streams, &mut *out, &mut *err)
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"chaos-run-scenario: the harness runs on Linux alone\n");
    2
}
