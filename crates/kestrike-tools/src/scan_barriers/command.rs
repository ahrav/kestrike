//! One library entry serves the barrier scan's commands `limits`, `select`, `identity`, `scan` and
//! `judge`. [`run`] parses its arguments before any file read. A help request writes its help and
//! returns 0, and a usage fault writes its refusal and returns 2. A command that reads a file opens it
//! once, by its path with empty and `.` components dropped. A refused command writes
//! `scan-barriers: refused: <sentence>` on standard error and returns 2, and a fault writes
//! `scan-barriers: <statement>` and returns 1; the files a command wrote ahead of either stay.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::declaration::load_declaration;
use super::identity::identity;
use super::judge::{CREDITED, LIMITS, MISSING, Malformed, REFUSED, judge};
use super::refusal::{Class, End, Fault, Refusal};
use super::scan::{read_pure, scan, write_output};
use super::select;
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any};
use crate::environ::Environ;
use crate::fixtures;
use crate::json::{self, DEPTH_REASON, Object, Value};
use crate::paths::pure_bytes;
use crate::python;
use crate::stream::Unbuffered;
use crate::text::{Text, newlines, text};

const TOOL: &str = "scan-barriers";
const STREAM_FAILED: u8 = 120;
const DECLARATION: &str = "verification/barriers/expected.json";
const JUDGED_DEPTH: usize = 900;

const HELP: &str = concat!(
    "usage: scan-barriers [-h] {limits,select,identity,scan,judge} ...\n\n",
    "Scan AArch64 function extents for sufficient barriers.\n\n",
    "positional arguments:\n",
    "  {limits,select,identity,scan,judge}\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
);
const LIMITS_HELP: &str = concat!(
    "usage: scan-barriers limits [-h]\n\n",
    "optional arguments:\n",
    "  -h, --help  show this help message and exit\n",
);
const SELECT_HELP: &str = concat!(
    "usage: scan-barriers select [-h] --cargo-json CARGO_JSON\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --cargo-json CARGO_JSON\n",
);
const IDENTITY_HELP: &str = concat!(
    "usage: scan-barriers identity [-h] --cargo-json CARGO_JSON --target-features TARGET_FEATURES ",
    "--pins PINS --output OUTPUT\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --cargo-json CARGO_JSON\n",
    "  --target-features TARGET_FEATURES\n",
    "  --pins PINS\n",
    "  --output OUTPUT\n",
);
const SCAN_HELP: &str = concat!(
    "usage: scan-barriers scan [-h] --executable EXECUTABLE --output OUTPUT ",
    "[--declaration DECLARATION] [--demangler DEMANGLER] [--identity IDENTITY] [--extents EXTENTS]\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --executable EXECUTABLE\n",
    "  --output OUTPUT\n",
    "  --declaration DECLARATION\n",
    "  --demangler DEMANGLER\n",
    "  --identity IDENTITY\n",
    "  --extents EXTENTS\n",
);
const JUDGE_HELP: &str = concat!(
    "usage: scan-barriers judge [-h] --extents EXTENTS\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --extents EXTENTS\n",
);

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
const LIMITS_OPTIONS: [Opt; 1] = [HELP_ROW];
const SELECT_OPTIONS: [Opt; 2] = [HELP_ROW, value(&["--cargo-json"], true)];
const IDENTITY_OPTIONS: [Opt; 5] = [
    HELP_ROW,
    value(&["--cargo-json"], true),
    value(&["--target-features"], true),
    value(&["--pins"], true),
    value(&["--output"], true),
];
const SCAN_OPTIONS: [Opt; 7] = [
    HELP_ROW,
    value(&["--executable"], true),
    value(&["--output"], true),
    value(&["--declaration"], false),
    value(&["--demangler"], false),
    value(&["--identity"], false),
    value(&["--extents"], false),
];
const JUDGE_OPTIONS: [Opt; 2] = [HELP_ROW, value(&["--extents"], true)];

const fn value(names: &'static [&'static str], required: bool) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required,
            check: any,
        },
    }
}

fn word(
    word: &'static str,
    tool: &'static str,
    help: &'static str,
    options: &'static [Opt],
) -> Word<'static> {
    Word {
        word,
        reader: Reader::new(tool, usage(help), help, Prefixes::Select, options),
    }
}

fn usage(help: &str) -> &str {
    help.split_once("\n\n").map_or(help, |(usage, _)| usage)
}

/// `run` parses `args`, the arguments behind the program's name, and runs the command with the
/// process's environment, standard output and standard error; `scan`'s default declaration and
/// `judge`'s declaration stand under `top`.
///
/// A write of a standard stream past the soft file size limit returns `EFBIG` where the process
/// catches SIGXFSZ with the handler of [`crate::stream::catch_file_size_signal`], and `run` returns
/// 120. [`Unbuffered`] discards writes to a closed standard-stream descriptor, and `run` then returns
/// the command's exit.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let environ: Environ = std::env::vars_os().collect();
    command(
        top,
        args,
        &environ,
        &mut Unbuffered(stdout.as_fd()),
        &mut Unbuffered(stderr.as_fd()),
    )
}

struct Done {
    out: Vec<u8>,
    err: String,
    exit: u8,
}

impl Done {
    fn out(out: impl Into<Vec<u8>>, exit: u8) -> Self {
        Self {
            out: out.into(),
            err: String::new(),
            exit,
        }
    }
}

/// `command` returns the command's exit with its text on `out` and its site lines on `err`, 2 with a
/// refusal line on `err`, or 1 with a fault line on `err`. If writing to `out` fails, `command` tries
/// to report the error on `err`, and a failed write to either stream returns 120. The children of
/// `identity` and `scan` start with `environ`.
pub(crate) fn command(
    top: &Path,
    args: &[OsString],
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let words = [
        word(
            "limits",
            "scan-barriers limits",
            LIMITS_HELP,
            &LIMITS_OPTIONS,
        ),
        word(
            "select",
            "scan-barriers select",
            SELECT_HELP,
            &SELECT_OPTIONS,
        ),
        word(
            "identity",
            "scan-barriers identity",
            IDENTITY_HELP,
            &IDENTITY_OPTIONS,
        ),
        word("scan", "scan-barriers scan", SCAN_HELP, &SCAN_OPTIONS),
        word("judge", "scan-barriers judge", JUDGE_HELP, &JUDGE_OPTIONS),
    ];
    let done = match Commands::new(TOOL, usage(HELP), HELP, &words).parse(args) {
        Parsed::Help(text) => Ok(Done::out(text, 0)),
        Parsed::Refused { code, text } => {
            return written(err, text.as_bytes()).map_or(STREAM_FAILED, |()| code);
        }
        Parsed::Run((at, values)) => commanded(top, words[at].word, &values, environ),
    };
    let done = match done {
        Ok(done) => done,
        Err(End::Refused(refusal)) => {
            let line = format!("{TOOL}: refused: {}\n", refusal.sentence());
            return written(err, line.as_bytes()).map_or(STREAM_FAILED, |()| REFUSED);
        }
        Err(End::Fault(fault)) => {
            let line = format!("{TOOL}: {}\n", fault.statement());
            return written(err, line.as_bytes()).map_or(STREAM_FAILED, |()| MISSING);
        }
    };
    if !done.out.is_empty()
        && let Err(error) = written(out, &done.out)
    {
        let line = format!("{TOOL}: standard output: {error}\n");
        let _ = written(err, line.as_bytes());
        return STREAM_FAILED;
    }
    if done.err.is_empty() {
        return done.exit;
    }
    written(err, done.err.as_bytes()).map_or(STREAM_FAILED, |()| done.exit)
}

fn commanded(top: &Path, word: &str, values: &Values, environ: &Environ) -> Result<Done, End> {
    let given = |name: &str| values.get(name).unwrap_or_default();
    let named = |name: &str| values.get(name).filter(|value| !value.is_empty());
    match word {
        "limits" => Ok(Done::out(format!("{}\n", LIMITS.join("\n")), CREDITED)),
        "select" => {
            let lines = lines(&read(given("--cargo-json"), Decode::Replaced)?);
            let chosen = select(&borrowed(&lines))?;
            let mut printed = chosen
                .to_os()
                .ok_or_else(|| {
                    Refusal::new(text!(
                        "the selected path ",
                        chosen.repr(),
                        " holds a surrogate with no byte form"
                    ))
                })?
                .into_vec();
            printed.push(b'\n');
            Ok(Done::out(printed, CREDITED))
        }
        "identity" => {
            let lines = lines(&read(given("--cargo-json"), Decode::Replaced)?);
            let pins = Text::from(read(given("--pins"), Decode::Strict)?).splitlines();
            let features = given("--target-features");
            let record = identity(&borrowed(&lines), features, &pins, top, environ)?;
            let text = format!("{}\n", json::indented_in_order(&record));
            write_output(Path::new(given("--output")), &text)?;
            Ok(Done::out(String::new(), CREDITED))
        }
        "scan" => {
            let declaration = values
                .get("--declaration")
                .map_or_else(|| top.join(DECLARATION), PathBuf::from);
            let sites = load_declaration(&declaration)?;
            let recorded = named("--identity").map(parsed_identity).transpose()?;
            let demangler = values
                .get("--demangler")
                .map_or_else(|| Text::from("llvm-cxxfilt"), Text::from_os)
                .split();
            let executable = given("--executable");
            let scanned = scan(executable, &sites, &demangler, recorded.as_ref(), environ)?;
            if let (Some(path), Some(extents)) = (named("--extents"), scanned.extents()) {
                let text = format!("{}\n", json::indented_by_nonfinite(extents, 2));
                write_output(Path::new(path), &text)?;
            }
            let report = scanned.report();
            let text = format!("{}\n", json::indented_by_nonfinite(report, 2));
            write_output(Path::new(given("--output")), &text)?;
            Ok(Done {
                out: Vec::new(),
                err: site_lines(report),
                exit: scanned.code(),
            })
        }
        "judge" => judged(top, given("--extents")),
        other => unreachable!("the reader returns a word of `command`'s table, not {other}"),
    }
}

#[derive(Clone, Copy)]
enum Decode {
    Replaced,
    Strict,
}

/// `read` reads the file `path` names with its empty and `.` components dropped, decodes it as UTF-8,
/// with U+FFFD for each ill-formed sequence under [`Decode::Replaced`], and reads `\r\n` and a lone
/// `\r` as `\n`.
///
/// # Errors
///
/// A failed open or read, and bytes that are no UTF-8 under [`Decode::Strict`], give
/// [`End::Refused`].
fn read(path: &OsStr, decode: Decode) -> Result<String, End> {
    read_text(path, decode).map_err(|statement| End::Refused(Refusal::new(statement)))
}

fn read_text(path: &OsStr, decode: Decode) -> Result<String, Text> {
    let bytes = read_pure(path, fixtures::close)?;
    let text = match decode {
        Decode::Replaced => String::from_utf8_lossy(&bytes).into_owned(),
        Decode::Strict => String::from_utf8(bytes)
            .map_err(|error| text!("the file is no UTF-8: ", error.utf8_error().to_string()))?,
    };
    Ok(newlines(text))
}

fn lines(text: &str) -> Vec<Text> {
    Text::from(text).splitlines()
}

fn borrowed(lines: &[Text]) -> Vec<&str> {
    lines
        .iter()
        .map(|line| line.to_str().expect("a line of decoded UTF-8 is a text"))
        .collect()
}

/// `parsed_identity` reads the identity file `path` names as strict UTF-8 and parses it as JSON.
///
/// # Errors
///
/// A failed read and a text that is no JSON give [`End::Refused`]; nesting deeper than
/// [`json::MAX_DEPTH`] gives a [`Fault`] of class `RecursionError`.
fn parsed_identity(path: &OsStr) -> Result<Value, End> {
    let text = read(path, Decode::Strict)?;
    json::parse(&text).map_err(|error| {
        if error.reason() == DEPTH_REASON {
            End::Fault(Fault::new(
                Class::RecursionError,
                text!(
                    "the identity file ",
                    Text::from_os(path).repr(),
                    " nests deeper than ",
                    json::MAX_DEPTH,
                    " levels"
                ),
            ))
        } else {
            End::Refused(Refusal::new(error.to_string()))
        }
    })
}

/// `site_lines` holds `scan-barriers: <site>: <verdict>` for each site of `report`, with ` (<reason>)`
/// after the verdict when the site's `reason` is truthy, then `scan-barriers: refused: <reason>` when
/// the report's `reason` is truthy.
fn site_lines(report: &Value) -> String {
    let Value::Object(report) = report else {
        unreachable!("a scan's report is an object")
    };
    let mut lines = String::new();
    let entries = match report.get("sites") {
        Some(Value::Array(entries)) => entries.as_slice(),
        _ => &[],
    };
    for entry in entries {
        let Value::Object(entry) = entry else {
            unreachable!("a judged entry is an object")
        };
        let shown = |key: &str| entry.get(key).map_or_else(Text::new, python::str_of);
        let mut line = text!(TOOL, ": ", shown("site"), ": ", shown("verdict"));
        if entry.get("reason").is_some_and(python::truthy) {
            line = text!(line, " (", shown("reason"), ")");
        }
        lines.push_str(&format!("{line}\n"));
    }
    if let Some(reason) = report.get("reason").filter(|reason| python::truthy(reason)) {
        lines.push_str(&format!("{TOOL}: refused: {}\n", python::str_of(reason)));
    }
    lines
}

/// `judged` returns `judge`'s one JSON document, with its exit: `refused` with the committed
/// declaration's refusal and exit 2; `unread` with the statement for an extents file that cannot be
/// read, decoded as UTF-8 or parsed as JSON, and exit 1; `malformed` with the class and the sentence or
/// the statement of [`judge`]'s error, and exit 1; else `credited`, `sha256`, `sites` and `machine`,
/// and exit 0. The file is read once, so the four members belong to the bytes judged.
///
/// # Errors
///
/// A fault of the committed declaration ends the command with no document.
fn judged(top: &Path, file: &OsStr) -> Result<Done, End> {
    let document = |key: &str, value: Value, exit: u8| {
        let mut document = Object::new();
        document.insert(key, value);
        Ok(Done::out(json::dump(&Value::Object(document)), exit))
    };
    let sites = match load_declaration(&top.join(DECLARATION)) {
        Ok(sites) => sites,
        Err(End::Refused(refusal)) => {
            return document(
                "refused",
                Value::String(refusal.sentence().clone()),
                REFUSED,
            );
        }
        Err(fault) => return Err(fault),
    };
    let shown = Text::from_os(OsStr::from_bytes(&pure_bytes(file.as_bytes())));
    let extents = match read_text(file, Decode::Strict).and_then(|text| {
        if nesting(&text) > JUDGED_DEPTH {
            return Err(text!(
                "the record nests deeper than ",
                JUDGED_DEPTH,
                " levels"
            ));
        }
        json::parse(&text).map_err(|error| Text::from(error.to_string()))
    }) {
        Ok(extents) => extents,
        Err(statement) => {
            let unread = text!("unreadable ", shown, ": ", statement);
            return document("unread", Value::String(unread), MISSING);
        }
    };
    let judgment = match judge(&extents, &sites) {
        Ok(judgment) => judgment,
        Err(malformed) => {
            let mut shape = Object::new();
            shape.insert("class", Value::String(Text::from(malformed.class().name())));
            let (key, words) = match malformed {
                Malformed::Sentence(sentence) => ("sentence", sentence),
                Malformed::Raised(_, statement) => ("statement", statement),
            };
            shape.insert(key, Value::String(words));
            return document("malformed", Value::Object(shape), MISSING);
        }
    };
    let Value::Object(record) = &extents else {
        unreachable!("a judged extents record is an object")
    };
    let member = |key: &str| {
        record
            .get(key)
            .cloned()
            .expect("a judged record names its machine and digest")
    };
    let mut judged = Object::new();
    judged.insert("credited", Value::Bool(judgment.credited()));
    judged.insert("sha256", member("sha256"));
    judged.insert("sites", Value::Array(judgment.entries().to_vec()));
    judged.insert("machine", member("machine"));
    Ok(Done::out(json::dump(&Value::Object(judged)), CREDITED))
}

fn nesting(text: &str) -> usize {
    let (mut depth, mut deepest, mut quoted, mut escaped) = (0usize, 0usize, false, false);
    for byte in text.bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b'[' | b'{' if !quoted => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

fn written(stream: &mut dyn Write, text: &[u8]) -> io::Result<()> {
    stream.write_all(text)?;
    stream.flush()
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
