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
    use crate::chaos_harness::{Judge, Start, run_scenario};
    use crate::stream::{catch_file_size_signal, emit};
    use crate::{judges, tools};

    /// The judge tools a ledger row's `judge` may name.
    const JUDGES: [&str; 6] = [
        tools::chaos_judge_figure::NAME,
        tools::chaos_judge_invariant::NAME,
        tools::chaos_judge_ordering_validity::NAME,
        tools::chaos_judge_reach::NAME,
        tools::chaos_judge_reach_validity::NAME,
        tools::chaos_judge_validity::NAME,
    ];

    /// `run` catches SIGXFSZ, so a write past the soft file size limit fails with `EFBIG`, and a
    /// program the harness starts takes the signal at its default action after `execve`. The harness
    /// starts each judge as `current_exe` with the resolved `top` and the judge tool's name.
    pub fn run(top: &Path, args: &[OsString]) -> u8 {
        let refused = |line: String| emit(io::stderr().as_fd(), &line).map_or(120, |()| 2);
        if let Err(error) = catch_file_size_signal() {
            return refused(format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"));
        }
        let (top, program) = match (top.canonicalize(), std::env::current_exe()) {
            (Ok(top), Ok(program)) => (top, program),
            (Err(error), _) | (_, Err(error)) => {
                return refused(format!(
                    "{NAME}: cannot resolve the top or this program: {error}\n"
                ));
            }
        };
        let library = |name: &str| judges::digest(name).expect("the build hashes the library");
        let judged = library("chaos_judges");
        let judges: Vec<Judge<'_>> = JUDGES
            .iter()
            .map(|tool| Judge {
                tool,
                digest: judged,
            })
            .collect();
        let program = [program.into_os_string(), top.clone().into_os_string()];
        let start = Start {
            top: &top,
            tool: NAME,
            digest: library("chaos_harness"),
            judges: &judges,
            program: &program,
        };
        let environ: crate::environ::Environ = std::env::vars_os().collect();
        run_scenario(
            &start,
            args,
            &environ,
            &mut io::stdout().lock(),
            &mut io::stderr().lock(),
        )
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"chaos-run-scenario: the harness runs on Linux alone\n");
    1
}
