//! The read-only word `running-file`, which names the file a running reconciler service was started from and
//! each executable its deployment can start.
//!
//! The command lines the word refuses go through the built program. An expected line is written out here.

use std::ffi::OsStr;

use super::*;

/// The line with which `parse` refuses a command line of the word.
const REFUSED: &str = "expected `--kept <file>` any number of times after running-file, each path absolute and \
                       none given twice";

/// Each command line of the word that the program refuses ends 2 with nothing on standard output and, on
/// standard error, the word's refusal and the usage: a relative path, a path given twice, also where the two
/// spellings differ and are equal as paths, a `--kept` with no path behind it, and any other argument. The
/// paths name no file, and the refusal is the whole of standard error, so no line of a read stands beside it.
#[test]
fn a_refused_command_line_ends_2_with_the_usage_and_nothing_on_standard_output() {
    let refusal = format!("kestrike-reconciler: {REFUSED}\n{}", init::USAGE);
    let lines: [&[&str]; 8] = [
        &["--kept", "relative/kept"],
        &["--kept", "/nonexistent/kept", "--kept", "/nonexistent/kept"],
        &[
            "--kept",
            "/nonexistent/kept",
            "--kept",
            "/nonexistent//kept/",
        ],
        &["--kept"],
        &["--kept", "/nonexistent/kept", "--kept"],
        &["/nonexistent/kept"],
        &["--config", "/nonexistent/config.json"],
        &["--kept", "/nonexistent/kept", "--unit", "/nonexistent/unit"],
    ];
    for words in lines {
        let args: Vec<&OsStr> = (["running-file"].iter().chain(words))
            .map(OsStr::new)
            .collect();
        let output = binary(&args);
        let printed = String::from_utf8_lossy(&output.stdout).into_owned();
        assert_eq!(
            (output.status.code(), printed, stderr(&output)),
            (Some(2), String::new(), refusal.clone()),
            "{words:?}"
        );
    }
}
