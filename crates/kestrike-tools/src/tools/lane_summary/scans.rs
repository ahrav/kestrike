//! The step summaries of the barrier scan and of the tag comparison inspection. Each reads the
//! scan's report, a JSON object, and appends one heading, one identity line, a line for each
//! site and, for a refused scan, its reason. A member the report lacks prints as `None`. A
//! report the summary refuses leaves the file without a line of it.

use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use crate::json::Value;
use crate::python::{self, int_text, str_3_9, truthy, type_name};
use crate::text::Text;
use crate::tools::json_field::document::{
    Stop, backslashed, get, iterate, join, load, members, utf8,
};

/// The text an f-string writes for a member: the value as `str` gives it, or `None` for an
/// absent one.
fn shown(value: Option<&Value>) -> Text {
    value.map_or_else(|| Text::from("None"), str_3_9)
}

/// Python's `value.get(key) or {}` followed by reads of the result: the member where it is
/// truthy, and no member otherwise.
fn truthy_member<'v>(value: &'v Value, key: &str) -> Result<Option<&'v Value>, Stop> {
    Ok(get(value, key)?.filter(|found| truthy(found)))
}

/// `inner.get(key)` for the `inner` that [`truthy_member`] gave, where an absent `inner` is an
/// empty object.
fn within<'v>(inner: Option<&'v Value>, key: &str) -> Result<Option<&'v Value>, Stop> {
    match inner {
        Some(inner) => get(inner, key),
        None => Ok(None),
    }
}

fn exit_code(code: &Text) -> Result<Text, Stop> {
    let refused = || Stop::refused(format!("the exit {} is no integer", backslashed(code)));
    let digits = code.to_str().ok_or_else(refused)?;
    let code = int_text(digits).map_err(|_| refused())?;
    Ok(Text::from(code.to_string()))
}

fn pieces(parts: &[&Text]) -> Text {
    let mut line = Text::new();
    for part in parts {
        line.push_text(part);
    }
    line
}

fn word(text: &str) -> Text {
    Text::from(text)
}

/// The words a site's line ends with: `; ` and the site's reason where it has one, then
/// `; calls ` and its calls where it has some.
fn ending(site: &Value) -> Result<Text, Stop> {
    let mut line = Text::new();
    if truthy_member(site, "reason")?.is_some() {
        line.push_str("; ");
        line.push_text(&str_3_9(members(site, &["reason"])?));
    }
    if truthy_member(site, "calls")?.is_some() {
        line.push_str("; calls ");
        line.push_text(&join(", ", members(site, &["calls"])?, "the site's calls")?);
    }
    Ok(line)
}

fn credited(report: &Value) -> Result<&'static str, Stop> {
    Ok(if truthy(members(report, &["credited"])?) {
        "credited"
    } else {
        "red"
    })
}

fn sites(report: &Value) -> Result<Vec<Value>, Stop> {
    match get(report, "sites")? {
        Some(sites) => Ok(iterate(sites, "the report's sites")?.into_owned()),
        None => Ok(Vec::new()),
    }
}

/// `append` writes `lines`, each with a line feed, to the end of the file at `summary`, which it
/// creates where none stands.
///
/// # Errors
///
/// `append` refuses a file that cannot be opened for appending or written, and lines that hold
/// a lone surrogate, which leave a file it created empty and one that stood as it stood.
fn append(summary: &OsStr, lines: &[Text]) -> Result<String, Stop> {
    let failed =
        |error: std::io::Error| Stop::refused(format!("{}: {error}", Path::new(summary).display()));
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(summary)
        .map_err(failed)?;
    let mut text = utf8(&Text::join("\n", lines))?;
    text.push('\n');
    file.write_all(text.as_bytes()).map_err(failed)?;
    Ok(String::new())
}

/// The barrier scan's summary: the verdict with the scan's exit `code`, the revision and the
/// run, the executable with its digest, each site with its verdict, symbol, address, size and
/// count of barrier words, and the reason of a refused scan.
///
/// # Errors
///
/// `barriers` refuses a `code` that is no integer, a report that cannot be read or is no JSON
/// object, one without `credited` or `executable`, an `identity` or a `ci` that is neither an
/// object nor a false value, a site without `site`, `verdict` or `symbol`, barriers that have
/// no length, and calls that are no strings; it then leaves the summary as it stood.
pub fn barriers(report: &OsStr, summary: &OsStr, code: &Text) -> Result<String, Stop> {
    let code = exit_code(code)?;
    let report = load(report)?;
    let identity = truthy_member(&report, "identity")?;
    let ci = match identity {
        Some(identity) => truthy_member(identity, "ci")?,
        None => None,
    };
    let mut lines = vec![
        pieces(&[
            &word("### Barrier scan: "),
            &word(credited(&report)?),
            &word(" (exit "),
            &code,
            &word(")"),
        ]),
        pieces(&[
            &word("- revision "),
            &shown(within(identity, "revision")?),
            &word(", run "),
            &shown(within(ci, "GITHUB_RUN_ID")?),
            &word(" attempt "),
            &shown(within(ci, "GITHUB_RUN_ATTEMPT")?),
            &word("; the scan gates rust-gate and credits no obligation record"),
        ]),
        pieces(&[
            &word("- `"),
            &str_3_9(members(&report, &["executable"])?),
            &word("` sha256 "),
            &shown(get(&report, "sha256")?),
        ]),
    ];
    for site in sites(&report)? {
        let words = match get(&site, "barriers")? {
            Some(barriers) => python::len(barriers).ok_or_else(|| {
                Stop::refused(format!(
                    "a {} of barriers has no length",
                    type_name(barriers)
                ))
            })?,
            None => 0,
        };
        lines.push(pieces(&[
            &word("- "),
            &str_3_9(members(&site, &["site"])?),
            &word(": "),
            &str_3_9(members(&site, &["verdict"])?),
            &word(", `"),
            &str_3_9(members(&site, &["symbol"])?),
            &word("` at "),
            &shown(get(&site, "address")?),
            &word(" size "),
            &shown(get(&site, "size")?),
            &word(&format!(", {words} DMB words")),
            &ending(&site)?,
        ]));
    }
    if truthy_member(&report, "reason")?.is_some() {
        let reason = str_3_9(members(&report, &["reason"])?);
        lines.push(pieces(&[&word("- refused: "), &reason]));
    }
    append(summary, &lines)
}

/// The tag comparison inspection's summary: the verdict with the inspection's exit `code`, the
/// machine, the executable with its digest, revision and LTO setting, each site with what it
/// expects, its verdict, symbol, address, size and decision, and the reason of an inspection
/// that was refused ahead of its sites.
///
/// # Errors
///
/// `tag_compare` refuses a `code` that is no integer, a report that cannot be read or is no
/// JSON object, one without `credited`, an `identity` that is neither an object nor a false
/// value, a site without `site`, `expect`, `verdict` or `symbol`, and calls that are no
/// strings; it then leaves the summary as it stood.
pub fn tag_compare(report: &OsStr, summary: &OsStr, code: &Text) -> Result<String, Stop> {
    let code = exit_code(code)?;
    let report = load(report)?;
    let identity = truthy_member(&report, "identity")?;
    let mut lines = vec![
        pieces(&[
            &word("### Tag comparison inspection: "),
            &word(credited(&report)?),
            &word(" (exit "),
            &code,
            &word(")"),
        ]),
        pieces(&[
            &word("- "),
            &shown(get(&report, "machine")?),
            &word(" `"),
            &shown(within(identity, "executable")?),
            &word("` sha256 "),
            &shown(get(&report, "sha256")?),
            &word(", revision "),
            &shown(within(identity, "revision")?),
            &word(", LTO "),
            &shown(within(identity, "lto")?),
        ]),
    ];
    for site in sites(&report)? {
        lines.push(pieces(&[
            &word("- "),
            &str_3_9(members(&site, &["site"])?),
            &word(" (expects "),
            &str_3_9(members(&site, &["expect"])?),
            &word("): "),
            &str_3_9(members(&site, &["verdict"])?),
            &word(", `"),
            &str_3_9(members(&site, &["symbol"])?),
            &word("` at "),
            &shown(get(&site, "address")?),
            &word(" size "),
            &shown(get(&site, "size")?),
            &word(", decision "),
            &shown(get(&site, "decision")?),
            &ending(&site)?,
        ]));
    }
    if truthy_member(&report, "reason")?.is_some() && truthy_member(&report, "sites")?.is_none() {
        let reason = str_3_9(members(&report, &["reason"])?);
        lines.push(pieces(&[&word("- refused: "), &reason]));
    }
    append(summary, &lines)
}
