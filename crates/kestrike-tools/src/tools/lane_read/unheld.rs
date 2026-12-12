//! `unheld` checks the workspace lane's `unheld.txt` against the lane script's `MOUNT_CASE` list.
//! Its exit 0 tells the lane that five listed tests each passed with their bodies run.

use std::ffi::OsStr;

use crate::text::newlines;
use crate::tools::json_field::document::{Stop, read};
use crate::verify_receipts::{case_lines, mount_cases, passed_once, repeated, stands_once};

const CASES: usize = 5;

/// The start of the line a case that mounts prints once its body ran, ahead of the case's name.
const BODY: &str = "body ran ";

/// A test's path: two or more words of ASCII letters, digits and `_`, joined by `::`.
fn exact(name: &str) -> bool {
    let word = |part: &str| {
        !part.is_empty() && (part.bytes()).all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    };
    name.contains("::") && name.split("::").all(word)
}

/// `gap` returns the lane's failure line for the first broken rule, or `None`. The rules, in order:
/// `script` declares `MOUNT_CASE`; the list holds five names; each is a test's path; each stands
/// once; `output` holds each name's `test <name> ... ok` and `body ran <name>` lines once each;
/// `output` holds ten lines that are a case's line in any outcome, as the credit's [`case_lines`]
/// reads one, or start with `body ran `, so no such line of another case stands.
pub fn gap(script: &str, output: &str) -> Option<String> {
    let Some(cases) = mount_cases(script) else {
        return Some("scripts/rust-lane.sh names no MOUNT_CASE, the cases that mount".to_owned());
    };
    if cases.len() != CASES {
        let count = cases.len();
        let mount = if count == 1 {
            "case that mounts"
        } else {
            "cases that mount"
        };
        return Some(format!("MOUNT_CASE lists {count} {mount}, not five"));
    }
    if let Some(name) = cases.iter().find(|name| !exact(name)) {
        return Some(format!(
            "MOUNT_CASE lists '{name}', which is no exact name of a test"
        ));
    }
    if let Some(name) = repeated(&cases) {
        return Some(format!("MOUNT_CASE lists {name} twice"));
    }
    let ran =
        |case: &str| passed_once(output, case) && stands_once(output, &format!("{BODY}{case}"));
    if let Some(unrun) = cases.iter().find(|case| !ran(case)) {
        return Some(format!(
            "the case {unrun} did not run its body and pass once outside the hold"
        ));
    }
    let bodies = (output.split('\n')).filter(|line| line.starts_with(BODY));
    let found = case_lines(output).count() + bodies.count();
    let listed = cases.len();
    (found != 2 * listed).then(|| {
        format!(
            "unheld.txt holds {found} outcome and body lines, more than one of each for each of \
             the {listed} cases that mount"
        )
    })
}

/// `unheld` returns an empty string when [`gap`] returns `None` for the contents of `script` and
/// `file`.
///
/// # Errors
///
/// When [`gap`] returns a failure line, `unheld` returns a `Stop` for exit status 1 with that
/// line on standard output. It refuses a `script` or a `file` that cannot be read as UTF-8.
pub fn unheld(script: &OsStr, file: &OsStr) -> Result<String, Stop> {
    let script = newlines(read(script)?);
    match gap(&script, &read(file)?) {
        None => Ok(String::new()),
        Some(gap) => Err(Stop::exit(1, "").after(format!("{gap}\n"))),
    }
}

#[cfg(test)]
#[path = "unheld_tests.rs"]
mod tests;
