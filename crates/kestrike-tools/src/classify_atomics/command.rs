//! The command `check` reads a census, a catalog and an inventory, judges the census over the sources
//! under the top and writes one document. A usage fault writes the usage and a refusal on standard error
//! and returns 2; an input that cannot be read writes one error line on standard output and returns 2;
//! an end of the judgment writes one line on standard error and returns 1; a failed write returns 120.
//!
//! The caller trusts the checkout at `top`, whose sources the census names, and each file the options
//! name.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::judge::{Census, UNREAD_JOBS, Witness};
use super::{End, Store};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, any, unrecognized};
use crate::json::{self, Object, Value};
use crate::paths::pure_bytes;
use crate::selector::{self, REGISTRY};
use crate::stream::Unbuffered;
use crate::text::Text;

const TOOL: &str = "classify-atomics";
const STREAM_FAILED: u8 = 120;

const HELP: &str = concat!(
    "usage: classify-atomics [-h] [--census CENSUS] [--catalog CATALOG]\n",
    "                        [--inventory INVENTORY]\n",
    "                        {check}\n\n",
    "Validate the atomic-site census.\n\n",
    "positional arguments:\n",
    "  {check}\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --census CENSUS\n",
    "  --catalog CATALOG\n",
    "  --inventory INVENTORY\n",
);

const OPTIONS: [Opt; 5] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["command"],
        kind: Kind::Positional,
    },
    value(&["--census"]),
    value(&["--catalog"]),
    value(&["--inventory"]),
];

const fn value(names: &'static [&'static str]) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required: false,
            check: any,
        },
    }
}

/// `run` serves the command with the process's standard output and standard error; a write past the
/// soft file size limit returns 120 where the process catches SIGXFSZ.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    command(
        top,
        args,
        &mut Unbuffered(stdout.as_fd()),
        &mut Unbuffered(stderr.as_fd()),
    )
}

pub fn command(top: &Path, args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let reader = Reader::new(TOOL, usage(HELP), HELP, Prefixes::Select, &OPTIONS);
    let values = match parse(&reader, args) {
        Parsed::Run(values) => values,
        Parsed::Help(text) => return printed(out, err, text.as_bytes(), 0),
        Parsed::Refused { code, text } => {
            return written(err, text.as_bytes()).map_or(STREAM_FAILED, |()| code);
        }
    };
    let input = |name: &str, default: &str| match values.get(name) {
        Some(given) => (
            PathBuf::from(OsStr::from_bytes(&pure_bytes(given.as_bytes()))),
            Text::from_os(given),
        ),
        None => {
            let path = top.join(default);
            let shown = Text::from_os(path.as_os_str());
            (path, shown)
        }
    };
    let paths = [
        input("--census", "verification/atomics/census.json"),
        input("--catalog", "verification/obligations.json"),
        input("--inventory", "scripts/test-inventory.json"),
    ];
    let mut read = Vec::new();
    for (path, shown) in &paths {
        match read_json(path, shown) {
            Ok(value) => read.push(value),
            Err(error) => {
                let mut line = Object::new();
                line.insert("command", Value::String(Text::from("check")));
                line.insert("error", Value::String(error));
                let text = format!("{}\n", json::line(&Value::Object(line)));
                return printed(out, err, text.as_bytes(), 2);
            }
        }
    }
    // A given inventory is a declared one, as the receipt verifier hands it over.
    let given = values.get("--inventory").is_some();
    match judged(top, &read[0], &read[1], &read[2], given) {
        Ok((text, refused)) => printed(out, err, text.as_bytes(), u8::from(refused)),
        Err(end) => {
            let line = format!("{TOOL}: {end}\n");
            written(err, line.as_bytes()).map_or(STREAM_FAILED, |()| 1)
        }
    }
}

fn judged(
    top: &Path,
    census: &Value,
    catalog: &Value,
    inventory: &Value,
    given: bool,
) -> Result<(String, bool), End> {
    let judge = Census::new(catalog, inventory)?;
    let mut store = Store::new(top);
    let committed;
    let declared = if given {
        inventory
    } else {
        committed = self::declared(top, catalog, inventory)?;
        &committed
    };
    let judgment = cited(top, catalog, declared, |cited| {
        let mut source = |test: &Value, job: Option<&Value>| witness(cited, catalog, test, job);
        judge.judge(&mut store, census, &mut source)
    })??;
    let refused = !judgment.refusals.is_empty();
    let credited = !refused && judgment.reported.is_empty();
    let mut dispositions = Object::new();
    for (name, disposition) in judgment.dispositions {
        dispositions.insert(name, disposition);
    }
    let mut document = Object::new();
    document.insert("command", Value::String(Text::from("check")));
    document.insert("refusals", Value::Array(judgment.refusals));
    document.insert("dispositions", Value::Object(dispositions));
    document.insert("reported", Value::Array(judgment.reported));
    document.insert("credited", Value::Bool(credited));
    let text = json::indented_in_order_by(&Value::Object(document), 1);
    Ok((format!("{text}\n"), refused))
}

/// The committed `inventory` of the checkout at `top` as the selector declares it over the
/// registry and `catalog`: a test that a record alone lists stands in its job's holder there, and
/// a placement asks the holders.
pub(super) fn declared(top: &Path, catalog: &Value, inventory: &Value) -> Result<Value, End> {
    let failed = |error: selector::Error| End::Witness(error.to_string());
    let baseline = match inventory {
        Value::Object(inventory) => match inventory.get("baseline") {
            Some(Value::String(baseline)) => baseline.to_str(),
            _ => None,
        },
        _ => None,
    };
    let baseline = baseline.unwrap_or_default();
    let registry = selector::load_registry(&top.join(REGISTRY), baseline).map_err(failed)?;
    selector::declare(inventory, &registry, catalog).map_err(failed)
}

/// The reader of a witness's text by its test, the job and the module of the record that cites it.
/// An error holds the words of the read's fault.
pub type Cited<'r> = dyn FnMut(&Text, &Text, Option<&Text>) -> Result<String, String> + 'r;

/// `read` over the receipt verifier's reader of the tests that `catalog` cites.
#[cfg(target_os = "linux")]
pub(super) fn cited<T>(
    top: &Path,
    catalog: &Value,
    inventory: &Value,
    read: impl FnOnce(&mut Cited<'_>) -> T,
) -> Result<T, End> {
    let ended = crate::verify_receipts::cited_texts(top, catalog, inventory, read);
    ended.map_err(|fault| End::Witness(fault.to_string()))
}

/// The receipt verifier's catalog is compiled for Linux alone, so a run elsewhere has no reader.
#[cfg(not(target_os = "linux"))]
pub(super) fn cited<T>(
    _: &Path,
    _: &Value,
    _: &Value,
    read: impl FnOnce(&mut Cited<'_>) -> T,
) -> Result<T, End> {
    Ok(read(&mut |_, _, _| {
        Err("a witness is read on Linux alone".to_owned())
    }))
}

/// The module of the first record of `catalog` that cites `test` for `job`.
fn module_of<'c>(catalog: &'c Value, test: &Text, job: &Text) -> Option<&'c Text> {
    let member = |value: &'c Value, key: &str| match value {
        Value::Object(value) => value.get(key),
        _ => None,
    };
    let Some(Value::Array(records)) = member(catalog, "records") else {
        return None;
    };
    let named = |record: &&'c Value| {
        matches!(member(record, "job"), Some(Value::String(own)) if own == job)
            && selector::cited_tests(record).contains(test)
    };
    match member(records.iter().find(named)?, "module") {
        Some(Value::String(module)) => Some(module),
        _ => None,
    }
}

/// The text of the witness `test`, which a record of `job` in `catalog` cites, as `cited` reads
/// it. A test that a check names with no record is read as the workspace lane builds it.
pub(super) fn witness(
    cited: &mut Cited<'_>,
    catalog: &Value,
    test: &Value,
    job: Option<&Value>,
) -> Result<Witness, End> {
    // A record's job keys the reader's lookup beside the test, so a list or an object ends the check.
    if let Some(Value::Array(_) | Value::Object(_)) = job {
        let job = job.map(crate::python::repr).unwrap_or_default();
        return Err(End::Witness(format!(
            "the record's job {job} is a list or an object"
        )));
    }
    if let Some(Value::String(job)) = job
        && UNREAD_JOBS.iter().any(|unread| job == unread)
    {
        return Ok(Witness::Unread);
    }
    let Value::String(test) = test else {
        return Err(End::Witness(format!(
            "the witness test {} is no text",
            crate::python::repr(test)
        )));
    };
    let job = match job {
        None => &Text::from(selector::WORKSPACE),
        Some(Value::String(job)) => job,
        // A job that is no text names no lane, so nothing places the test.
        Some(_) => return Ok(Witness::Text(String::new())),
    };
    let text = cited(test, job, module_of(catalog, test, job));
    text.map(Witness::Text).map_err(End::Witness)
}

fn read_json(path: &Path, shown: &Text) -> Result<Value, Text> {
    let bytes = std::fs::read(path).map_err(|e| crate::text::text!(shown, ": ", e.to_string()))?;
    let text =
        String::from_utf8(bytes).map_err(|e| crate::text::text!(shown, ": ", e.to_string()))?;
    let text = crate::text::newlines(text);
    json::parse(&text).map_err(|e| crate::text::text!(shown, ": ", e.to_string()))
}

fn usage(help: &str) -> &str {
    help.split_once("\n\n").map_or(help, |(usage, _)| usage)
}

fn parse(reader: &Reader, args: &[OsString]) -> Parsed {
    let classified = args
        .iter()
        .take_while(|arg| *arg != "--")
        .all(|arg| reader.reads(arg).is_ok());
    if let Some(word) = word_at(reader, args).filter(|word| classified && !known(word)) {
        return reader.refuse(choice(word));
    }
    let (values, extras) = match reader.parse_known(args) {
        Parsed::Run(parsed) => parsed,
        Parsed::Help(text) => return Parsed::Help(text),
        Parsed::Refused { code, text } => return Parsed::Refused { code, text },
    };
    let word = values.get("command").unwrap_or_default();
    if !known(word) {
        return reader.refuse(choice(word));
    }
    if !extras.is_empty() {
        return reader.refuse(unrecognized(&extras));
    }
    Parsed::Run(values)
}

fn word_at<'a>(reader: &Reader, args: &'a [OsString]) -> Option<&'a OsStr> {
    let mut taking = false;
    for arg in args {
        let name = arg
            .as_bytes()
            .split(|&byte| byte == b'=')
            .next()
            .unwrap_or_default();
        let helps = name.starts_with(b"-h") || (name.len() > 2 && b"--help".starts_with(name));
        match reader.reads(arg) {
            Ok(Reads::Value) if taking => taking = false,
            Ok(Reads::Value) => return Some(arg),
            Ok(Reads::Option) if !taking && !helps => taking = name.len() == arg.len(),
            Ok(Reads::Unknown) if !taking => {}
            _ => return None,
        }
    }
    None
}

fn known(word: &OsStr) -> bool {
    word.as_bytes() == b"check"
}

fn choice(word: &OsStr) -> String {
    format!(
        "argument command: invalid choice: {} (choose from 'check')",
        Text::from_os(word).repr()
    )
}

fn written(stream: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()
}

fn printed(out: &mut dyn Write, err: &mut dyn Write, bytes: &[u8], exit: u8) -> u8 {
    match written(out, bytes) {
        Ok(()) => exit,
        Err(error) => {
            let line = format!("{TOOL}: standard output: {error}\n");
            let _ = written(err, line.as_bytes());
            STREAM_FAILED
        }
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
