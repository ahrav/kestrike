//! The `aggregate` command judges the lane artifacts of a workflow run against the checkout's
//! committed inventory, catalog and declarations, appends its lines to the run's step summary
//! where the environment names one, and reports them on standard error ahead of each
//! refusal's line. The step summary is written before the report, so a summary that cannot be
//! written ends the command as a crash with no report.

use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use super::admit::{Checkout, quint_blocks};
use super::aggregate::{Children, aggregate};
use super::children::Started;
use super::domains::lane_domains;
use super::fault::Fault;
use super::report::Output;
use super::shapes::Expected;
use super::starts::Starts;
use crate::args::Values;
use crate::environ::{self, Environ};
use crate::fixtures::close;
use crate::json::{Text, Value};

const COMMAND: &str = "aggregate";

/// The variable that names the file a workflow step appends its summary to.
const STEP_SUMMARY: &str = "GITHUB_STEP_SUMMARY";

/// `append_summary` appends `text` to the file at `path`, which it creates where none stands.
fn append_summary(path: &Path, text: &str) -> Result<(), Fault> {
    let failed = |error: std::io::Error| Fault::system(path, &error);
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .map_err(failed)?;
    let written = file.write_all(text.as_bytes());
    let closed = close(file);
    written.and(closed).map_err(failed)
}

/// `aggregated` is the command's report: the verdict of [`aggregate`] over the domains of
/// `event`, with the lines of [`super::aggregate::Verdict::report`] on standard error, each
/// lone surrogate written as a backslash escape, and in the file `summary` names.
fn aggregated(
    top: &Path,
    lanes: &Path,
    event: &str,
    expected: Expected<'_>,
    summary: Option<&OsStr>,
    children: &mut dyn Children,
) -> Result<Output, Fault> {
    let checkout = Checkout::read(top)?;
    let domains = lane_domains(event, top, &checkout.qualified, &checkout.inventory)?;
    let blocks = || quint_blocks(top, &checkout.catalog, &checkout.fuzz);
    let verdict = aggregate(lanes, event, expected, &domains, &blocks, children)?;
    let report = verdict.report(event)?;
    let lines: String = report
        .lines
        .iter()
        .map(|line| format!("{line}\n"))
        .collect();
    if let Some(summary) = summary.filter(|summary| !summary.is_empty()) {
        append_summary(Path::new(summary), &lines)?;
    }
    let mut output = Output::emit(COMMAND, report.refusals, report.extra);
    output.stderr.insert_str(0, &lines);
    Ok(output)
}

/// `commanded` returns the report of [`aggregated`], or the crash document of the fault that
/// ended it, with nothing on standard error. A fault of the class `Refusal`, the selector's
/// refusal of the inventory, registry or catalog, ends the command with exit 1, nothing on
/// standard output and the line `select_tests.Refusal: <reason>` on standard error.
fn commanded(
    top: &Path,
    lanes: &Path,
    event: &str,
    expected: Expected<'_>,
    summary: Option<&OsStr>,
    children: &mut dyn Children,
) -> Output {
    aggregated(top, lanes, event, expected, summary, children).unwrap_or_else(|fault| {
        if fault.class() == "Refusal" {
            Output::diagnostic(1, format!("select_tests.{fault}\n"))
        } else {
            Output::crashed(COMMAND, fault.to_string())
        }
    })
}

/// `aggregate_command` runs the command for the checkout at `top` with the parsed `values`,
/// whose `--lanes`, `--event`, `--revision`, `--run` and `--run-attempt` the argument rules
/// require, and the variables of `environ`. Its children are starts of this process's image.
pub(super) fn aggregate_command(top: &Path, values: &Values, environ: &Environ) -> Output {
    let text = |name: &str| {
        let value = values.get(name).unwrap_or_default();
        Value::String(Text::from_os(value))
    };
    let [revision, run, attempt] = ["--revision", "--run", "--run-attempt"].map(text);
    let expected = Expected {
        revision: &revision,
        run: &run,
        attempt: &attempt,
    };
    let lanes = Path::new(values.get("--lanes").unwrap_or_default());
    let event = values.get("--event").and_then(OsStr::to_str);
    let starts = Starts::own(top);
    let summary = environ::get(environ, STEP_SUMMARY).map(|path| path.as_os_str());
    match Started::new(&starts, expected) {
        Ok(mut children) => commanded(
            top,
            lanes,
            event.unwrap_or_default(),
            expected,
            summary,
            &mut children,
        ),
        Err(fault) => Output::crashed(COMMAND, fault.to_string()),
    }
}

#[cfg(test)]
#[path = "aggregate_command_tests.rs"]
mod tests;
