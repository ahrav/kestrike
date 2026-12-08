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
        Some(given) => PathBuf::from(given),
        None => top.join(default),
    };
    let paths = [
        input("--census", "verification/atomics/census.json"),
        input("--catalog", "verification/obligations.json"),
        input("--inventory", "scripts/test-inventory.json"),
    ];
    let mut read = Vec::new();
    for path in &paths {
        match read_json(path) {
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
    match judged(top, &read[0], &read[1], &read[2]) {
        Ok((text, refused)) => printed(out, err, text.as_bytes(), u8::from(refused)),
        Err(end) => {
            let line = format!("{TOOL}: {}\n", message(&end));
            written(err, line.as_bytes()).map_or(STREAM_FAILED, |()| 1)
        }
    }
}

fn judged(
    top: &Path,
    census: &Value,
    catalog: &Value,
    inventory: &Value,
) -> Result<(String, bool), End> {
    let judge = Census::new(catalog, inventory)?;
    let mut store = Store::new(top);
    let mut source = |test: &Value, job: Option<&Value>| witness(top, test, job);
    let judgment = judge.judge(&mut store, census, &mut source)?;
    let refused = !judgment.refusals.is_empty();
    let credited = !refused && judgment.reported.is_empty();
    let mut dispositions = Object::new();
    for (name, disposition) in judgment.dispositions {
        let Value::String(name) = name else {
            unreachable!("a disposition is keyed by a surface's name")
        };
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

pub(super) fn witness(top: &Path, test: &Value, job: Option<&Value>) -> Result<Witness, End> {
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
    let test = test.to_str().ok_or(End::NameEncoding)?;
    crate::control_text::control_text(top, test, OsStr::new("*"))
        .map(Witness::Text)
        .map_err(|error| End::Witness(error.to_string()))
}

fn read_json(path: &Path) -> Result<Value, Text> {
    let shown = Text::from_os(path.as_os_str());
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

fn message(end: &End) -> String {
    match end {
        End::UnhashablePath => "a list or an object names a source path".to_owned(),
        End::PathEncoding => "a source path holds a surrogate".to_owned(),
        End::PathNul => "a source path holds a NUL".to_owned(),
        End::SourceMemory => "a source read cannot reserve its memory".to_owned(),
        End::SourceEncoding => "a source is no UTF-8 text".to_owned(),
        End::MissingSpanSource => "the fn spans of an unreadable source are asked".to_owned(),
        End::GlobEntry => "a list of paths holds an entry that is no text".to_owned(),
        End::AbsoluteGlob => "a glob names an absolute path".to_owned(),
        End::GlobPattern => "a glob holds an embedded ** or a descending range".to_owned(),
        End::GlobIo { path, kind, errno } => format!(
            "the glob cannot read {}: {kind:?}{}",
            path.display(),
            errno.map_or_else(String::new, |e| format!(" (errno {e})"))
        ),
        End::GlobDepth { entry, limit } => {
            format!("the glob {} passes {limit} levels", entry.repr())
        }
        End::WordEntry => "a words entry is no object".to_owned(),
        End::SiteSource(name) => format!("{} reads as no source", name.repr()),
        End::NameEncoding => "a scanned name holds a surrogate".to_owned(),
        End::Via => "a writer's via is no text".to_owned(),
        End::Reads => "a surface's reads cannot be searched".to_owned(),
        End::WriterPath => "a writer's path is a list or an object".to_owned(),
        End::Foreign => "a surface's foreign entries cannot be read".to_owned(),
        End::StaticName(name) => format!("the static name {} is no word", name.repr()),
        End::Catalog => "the catalog's records cannot be read".to_owned(),
        End::Unhashable => "a check or a witness test is a list or an object".to_owned(),
        End::Listed => "a surface's operations or writers cannot be iterated".to_owned(),
        End::Witness(error) => format!("the witness reader failed: {error}"),
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
