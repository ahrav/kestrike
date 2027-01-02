//! A child process of the tests, run to its end, with what it printed.

use std::process::Command;

/// Runs `command` to its end and returns its standard output, or, where it
/// does not start, exits other than 0 or prints bytes that are no UTF-8,
/// a line that names the command and the fault, with its standard error.
pub fn read(command: &mut Command) -> Result<String, String> {
    let run = command.output();
    let run = run.map_err(|error| format!("{command:?} did not start: {error}"))?;
    if !run.status.success() {
        let written = String::from_utf8_lossy(&run.stderr);
        return Err(format!("{command:?} ended with {}: {written}", run.status));
    }
    String::from_utf8(run.stdout).map_err(|error| format!("{command:?} printed no UTF-8: {error}"))
}

/// Runs `command` to its end and returns its standard output.
///
/// # Panics
///
/// Panics, naming the command, where it does not start, exits other than 0,
/// with its standard error, or prints bytes that are no UTF-8.
pub fn output(command: &mut Command) -> String {
    read(command).unwrap_or_else(|fault| panic!("{fault}"))
}
