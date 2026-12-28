//! The document commands print what the selector's loaders read, one JSON object and a line feed on
//! standard output at exit 0 with nothing on standard error: `inventory`, the declared inventory;
//! `registry`, the registry's rows at the inventory's baseline with each row's policy gap on a day;
//! `summaries`, a run's parsed summaries; `harness`, the harness kind of a qualified lane's target; and
//! `judged`, the report `run` prints beside the run's parsed summaries. Every refusal and fault of a
//! loader is exit 2 with one line `select-tests: <words>` on standard error and nothing on standard
//! output; `judged` exits 0 for every report, whose code and reason stand in the report.

use std::borrow::Cow;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::command::{
    CATALOG, STREAM_FAILED, answered, day_of, load_declared, load_with_catalog, local_day,
    parse_args, stopped, summaries_value, verdict, written,
};
use super::input::read_walked;
use super::{Error, Inputs, libtest_lane, parse_summaries, policy_gaps, read, read_stream};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Values, any};
use crate::json::{self, Object, Value};
use crate::text::Text;

pub(super) const WORDS: [&str; 5] = ["inventory", "registry", "summaries", "harness", "judged"];

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};

const fn option(names: &'static [&'static str], required: bool) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required,
            check: any,
        },
    }
}

const INVENTORY_OPTIONS: [Opt; 2] = [HELP_ROW, option(&["--catalog"], false)];
const REGISTRY_OPTIONS: [Opt; 2] = [HELP_ROW, option(&["--today"], false)];
const SUMMARIES_OPTIONS: [Opt; 2] = [HELP_ROW, option(&["--output"], false)];
const HARNESS_OPTIONS: [Opt; 2] = [HELP_ROW, option(&["--module"], true)];

const INVENTORY_HELP: &str = concat!(
    "usage: select-tests inventory [-h] [--catalog CATALOG]\n\n",
    "Print the declared inventory: the committed inventory with its ignores from the\n",
    "registry and its controls from the catalog, or from CATALOG where given.\n\n",
    "optional arguments:\n",
    "  -h, --help         show this help message and exit\n",
    "  --catalog CATALOG\n",
);
const REGISTRY_HELP: &str = concat!(
    "usage: select-tests registry [-h] [--today TODAY]\n\n",
    "Print the registry's rows and each row's policy gap on TODAY, the local day by\n",
    "default.\n\n",
    "optional arguments:\n",
    "  -h, --help     show this help message and exit\n",
    "  --today TODAY\n",
);
const SUMMARIES_HELP: &str = concat!(
    "usage: select-tests summaries [-h] [--output OUTPUT]\n\n",
    "Print the parsed summaries of the run in OUTPUT, or on standard input where no\n",
    "OUTPUT is given.\n\n",
    "optional arguments:\n",
    "  -h, --help       show this help message and exit\n",
    "  --output OUTPUT\n",
);
const HARNESS_HELP: &str = concat!(
    "usage: select-tests harness [-h] --module MODULE\n\n",
    "Print the harness kind, libtest or custom, of a qualified test lane's target.\n\n",
    "optional arguments:\n",
    "  -h, --help       show this help message and exit\n",
    "  --module MODULE\n",
);

fn usage(help: &str) -> &str {
    help.split_once("\n\n").map_or(help, |(usage, _)| usage)
}

fn parsed(
    tool: &'static str,
    help: &'static str,
    options: &'static [Opt],
    args: &[OsString],
) -> Parsed {
    Reader::new(tool, usage(help), help, Prefixes::Select, options).parse(args)
}

pub(super) fn command(
    top: &Path,
    word: &str,
    args: &[OsString],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    if word == "judged" {
        return judged(top, args, out, err);
    }
    let (tool, help, options): (&'static str, &'static str, &'static [Opt]) = match word {
        "inventory" => ("select-tests inventory", INVENTORY_HELP, &INVENTORY_OPTIONS),
        "registry" => ("select-tests registry", REGISTRY_HELP, &REGISTRY_OPTIONS),
        "summaries" => ("select-tests summaries", SUMMARIES_HELP, &SUMMARIES_OPTIONS),
        _ => ("select-tests harness", HARNESS_HELP, &HARNESS_OPTIONS),
    };
    let values = match answered(parsed(tool, help, options, args), out, err) {
        Ok(values) => values,
        Err(exit) => return exit,
    };
    let document = match word {
        "inventory" => inventory(top, &values),
        "registry" => registry(top, &values),
        "summaries" => summaries(&values),
        _ => harness(top, &values),
    };
    match document {
        Ok(document) => printed(out, &document),
        Err(error) => stopped(err, &error),
    }
}

fn printed(out: &mut dyn Write, document: &Value) -> u8 {
    let line = format!("{}\n", json::line(document));
    written(out, &line).map_or(STREAM_FAILED, |()| 0)
}

fn inventory(top: &Path, values: &Values) -> Result<Value, Error> {
    let catalog = values
        .get("--catalog")
        .map_or_else(|| top.join(CATALOG), PathBuf::from);
    load_with_catalog(top, &catalog, read_walked).map(|loaded| loaded.declared)
}

/// `registry` emits one `policy_gaps` entry per gap that [`policy_gaps`] returns for a row alone on the
/// selected day, keyed by the row's `cfg`, `target` and `id`, so a caller that judges a subset of the
/// rows picks its gaps by key.
fn registry(top: &Path, values: &Values) -> Result<Value, Error> {
    let today = match values.get("--today") {
        Some(day) => Text::from_os(day),
        None => local_day(),
    };
    let day = day_of(&today)?;
    let (_, registry) = load_declared(top)?;
    let mut rows = Vec::new();
    let mut gaps = Vec::new();
    for row in registry.rows() {
        rows.push(Value::Object(row.object().clone()));
        for gap in policy_gaps([row], day)? {
            let mut entry = Object::new();
            entry.insert("cfg", Value::String(row.key().cfg.clone()));
            entry.insert("target", Value::String(row.key().target.clone()));
            entry.insert("id", Value::String(row.key().id.clone()));
            entry.insert("gap", Value::String(gap));
            gaps.push(Value::Object(entry));
        }
    }
    let mut document = Object::new();
    document.insert("rows", Value::Array(rows));
    document.insert("policy_gaps", Value::Array(gaps));
    Ok(Value::Object(document))
}

fn summaries(values: &Values) -> Result<Value, Error> {
    let text = match values.get("--output") {
        Some(path) => read(Path::new(path))?,
        None => read_stream("<stdin>", io::stdin().lock())?,
    };
    Ok(summaries_value(&parse_summaries(&text)?))
}

fn harness(top: &Path, values: &Values) -> Result<Value, Error> {
    let module = values
        .get("--module")
        .map(Text::from_os)
        .unwrap_or_default();
    let (inventory, _) = load_declared(top)?;
    let lane = match &inventory {
        Value::Object(inventory) => match inventory.get("qualified") {
            Some(Value::Object(lanes)) => lanes.get_text(&module),
            _ => None,
        },
        _ => None,
    };
    let Some(lane) =
        lane.filter(|lane| matches!(lane, Value::Object(lane) if lane.get("target").is_some()))
    else {
        let reason = Text::from(format!(
            "the qualified cfg needs --module naming a test lane; {} is not one",
            module.repr()
        ));
        return Err(Error::Refused(super::Refusal::new(
            super::TOOL_FAILURE,
            reason,
        )));
    };
    let kind = if libtest_lane(top, lane)? {
        "libtest"
    } else {
        "custom"
    };
    let mut document = Object::new();
    document.insert("harness", Value::String(Text::from(kind)));
    Ok(Value::Object(document))
}

/// `judged` accepts the options of `run`; the document's `summaries` is null where the judgment ended
/// before the parse of `--output`, and for the miri-sweep cfg, which parses each seed's block apart.
fn judged(top: &Path, args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    judged_through(top, args, &|path| read(path).map(Cow::Owned), out, err)
}

/// `args` contains the arguments following `judged`. `judged_through` takes the text of `--list`,
/// `--ignored` and `--output`, and of each record under `--outcomes`, from `inputs`, which receives each path as its option spells it and
/// may lend the text, so callers can supply text from bytes they already hold. It reads the
/// committed inventory, registry and catalog under `top`, and the
/// clock for a default `--today`.
/// For a qualified lane, [`super::judge_rows`] reads the manifest of the lane's crate under `top`.
/// Under `--outcomes`, [`super::outcomes::recorded`] lists that directory from the file system, and the
/// judge reads the manifest of each `ordinary` crate of the inventory under `top`.
///
/// `judged_through` writes one document of `report` and `summaries` on `out` and returns 0 for
/// every delivered report, a refusal's included. Help returns the parser's code with its text on
/// `out`, an argument fault returns the parser's code with its diagnostic on `err`, and a failed
/// write of the document returns 120.
pub fn judged_through(
    top: &Path,
    args: &[OsString],
    inputs: &Inputs<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let mut words = vec![OsString::from("run")];
    words.extend_from_slice(args);
    let args = match answered(parse_args(&words), out, err) {
        Ok(args) => args,
        Err(exit) => return exit,
    };
    let (report, state) = verdict(top, &args, inputs);
    let summaries = state
        .summaries
        .as_deref()
        .map_or(Value::Null, summaries_value);
    let mut document = Object::new();
    document.insert("report", report);
    document.insert("summaries", summaries);
    printed(out, &Value::Object(document))
}

#[cfg(test)]
#[path = "documents_tests.rs"]
mod tests;
