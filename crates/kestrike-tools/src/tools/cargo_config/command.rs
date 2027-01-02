//! `record` writes a projection in which `null` stands for each configuration value, and `check`
//! reports only the names of refused variables or, if all variables pass, the names of refused
//! entries.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::time::Duration;

use super::NAME;
use super::merged::{LIMIT, merged};
use crate::environ::Environ;
use crate::genmc::configuration::{NotTable, projected, shapes_as_variable, shaping};
use crate::hit_gate::write_receipt;
use crate::json::{self, Object, Value};
use crate::text::Text;
use crate::tools::json_field::document::{Stop, finish};

pub const USAGE: &str = "\
usage: cargo-config record --directory DIR --output FILE [--toolchain NAME]
       cargo-config check --directory DIR [--toolchain NAME] [--assigned NAME]...";

#[derive(Default)]
struct Operands<'a> {
    directory: Option<&'a OsStr>,
    output: Option<&'a OsStr>,
    toolchain: Option<&'a OsStr>,
    assigned: Vec<&'a str>,
}

fn operands(args: &[OsString]) -> Option<Operands<'_>> {
    let mut read = Operands::default();
    let mut rest = args.iter();
    while let Some(option) = rest.next() {
        let value = rest.next()?.as_os_str();
        let slot = match option.to_str()? {
            "--directory" => &mut read.directory,
            "--output" => &mut read.output,
            "--toolchain" => &mut read.toolchain,
            "--assigned" => {
                read.assigned.push(value.to_str()?);
                continue;
            }
            _ => return None,
        };
        if slot.replace(value).is_some() {
            return None;
        }
    }
    Some(read)
}

fn projection(
    environ: &Environ,
    directory: &OsStr,
    toolchain: Option<&OsStr>,
    limit: Duration,
) -> Result<Object, Stop> {
    let config = merged(environ, directory, toolchain, limit)
        .map_err(|unread| Stop::refused(String::from(unread)))?;
    projected(&config).map_err(|NotTable(key)| {
        Stop::refused(format!(
            "the cargo configuration's {key} is a value other than a table"
        ))
    })
}

fn record(projection: Object, output: &OsStr) -> Result<String, Stop> {
    let text = format!("{}\n", json::text_sorted(&Value::Object(projection)));
    write_receipt(Path::new(output), &text)
        .map(|()| String::new())
        .map_err(|refusal| Stop::refused(refusal.to_string()))
}

fn variables(environ: &Environ, assigned: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = environ
        .iter()
        .filter_map(|(name, _)| name.to_str())
        .filter(|name| shapes_as_variable(name) && !assigned.contains(name))
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// `listed` formats names for a one-line refusal. It uses [`Text::repr`] for names containing a
/// single quote, a backslash, or a nonprintable code point.
fn listed(names: &[String]) -> String {
    let shown: Vec<String> = names
        .iter()
        .map(|name| {
            let repr = Text::from(name.as_str()).repr();
            if repr == format!("'{name}'") {
                name.clone()
            } else {
                repr
            }
        })
        .collect();
    shown.join(", ")
}

/// The alias `check` names: Cargo runs `alias.miri` in place of the `cargo-miri` subcommand that
/// the Miri and sweep lanes start behind their `check`.
const MIRI_ALIAS: &str = "miri";

/// `entries` includes every `[env]` key because Cargo passes those settings to the compilers,
/// build scripts, and tests it starts, and `alias.miri` behind them where the projection holds
/// [`MIRI_ALIAS`].
fn entries(projection: &Object) -> Vec<String> {
    let mut entries = shaping(projection).expect("a projection holds tables for build and env");
    if let Some(Value::Object(env)) = projection.get("env") {
        let mut names: Vec<&Text> = env.iter().map(|(name, _)| name).collect();
        names.sort();
        let mut names: Vec<String> = names.iter().map(|name| format!("env.{name}")).collect();
        names.retain(|name| !entries.contains(name));
        entries.extend(names);
    }
    if let Some(Value::Object(alias)) = projection.get("alias")
        && alias.get(MIRI_ALIAS).is_some()
    {
        entries.push(format!("alias.{MIRI_ALIAS}"));
    }
    entries
}

/// `answer` returns the standard output of `cargo-config` for `args` under `environ`, with `limit`
/// for Cargo's run.
///
/// # Errors
///
/// `answer` returns exit code 2 and `USAGE` for invalid arguments, including an `--assigned` name
/// that [`shapes_as_variable`] rejects. It returns exit code 1 with one sentence for a failed read
/// of the configuration, a `build`, `env` or `alias` that is a value other than a table, a refused
/// or failed write of `record`, and for `check` the names of the variables or, with those absent,
/// of the entries that shape a build, of every other `[env]` name and of `alias.miri`.
pub fn answer(args: &[OsString], environ: &Environ, limit: Duration) -> Result<String, Stop> {
    let usage = || Stop::exit(2, USAGE);
    let (word, rest) = args.split_first().ok_or_else(usage)?;
    let read = operands(rest).ok_or_else(usage)?;
    let directory = read.directory.ok_or_else(usage)?;
    match (word.to_str(), read.output) {
        (Some("record"), Some(output)) if read.assigned.is_empty() => record(
            projection(environ, directory, read.toolchain, limit)?,
            output,
        ),
        (Some("check"), None) if read.assigned.iter().all(|name| shapes_as_variable(name)) => {
            let set = variables(environ, &read.assigned);
            if !set.is_empty() {
                return Err(Stop::refused(format!(
                    "the environment sets {}, which Cargo or rustc reads as a compiler, flag, \
                     target, profile or source override",
                    listed(&set)
                )));
            }
            let set = entries(&projection(environ, directory, read.toolchain, limit)?);
            if set.is_empty() {
                Ok(String::new())
            } else {
                Err(Stop::refused(format!(
                    "the cargo configuration sets {}",
                    listed(&set)
                )))
            }
        }
        _ => Err(usage()),
    }
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let environ: Environ = std::env::vars_os().collect();
    finish(NAME, || answer(args, &environ, LIMIT))
}
