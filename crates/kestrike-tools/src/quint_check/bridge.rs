use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

use crate::process::{Environment, exec_last};

/// The script, as a path below the checkout's top.
const SCRIPT: &str = "quint/check.py";

// `run` starts the script for every case, so it requires an empty `RUN_TABLE`.
const _: () = assert!(
    super::RUN_TABLE.is_empty(),
    "a family of the run table runs through run_case, which the bridge does not call"
);

/// `run` replaces this process with `python3 <top>/quint/check.py` and `args`, so the script keeps
/// this process's ID, working directory, environment and streams; `run` prefixes a relative `top`
/// with `./`, so `python3` reads the script's path as a file name. `run` returns only where the
/// replacement fails: it writes one line to standard error and returns 2.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let mut command = Command::new("python3");
    command
        .arg(Path::new(".").join(top).join(SCRIPT))
        .args(args);
    let error = match exec_last(&mut command, Environment::Inherited) {
        Ok(()) => command.exec(),
        Err(error) => error,
    };
    let _ = writeln!(
        io::stderr(),
        "quint-check: error: python3 cannot be started: {error}"
    );
    2
}
