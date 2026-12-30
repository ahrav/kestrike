//! One run of one chaos scenario: the harness checks the ledger, the scenario and the run id, sweeps
//! a new root under the run id as campaign name, records the run in `chaos/runs/<run-id>/run.json`
//! and starts the judges.
//!
//! The run record is on file with `complete` false before the first campaign command starts. The
//! stop signals stay blocked while the final record is taken and written, so a stop the stopper saw
//! is in that record. Every line the harness prints follows the run record and the receipts.
//!
//! The archive, the campaign binary and the roots stand in one directory, the campaign's directory. The
//! run record names each of them, and each path below them, relative to it, as [`placed`] writes them.

use std::collections::BTreeSet;
use std::ffi::{CString, OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::Path;
use std::time::Instant;

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any, integer};
use crate::chaos_contract::locale;
use crate::chaos_judges::core::receipt::stamp_now;
use crate::chaos_judges::core::rows::is_name;
use crate::chaos_judges::core::values::cut;
use crate::chaos_judges::core::{Code, LEDGER_BYTES};
use crate::environ::{self, Environ};
use crate::json::{self, Integer, Object, Text, Value};
use crate::paths::resolve;
use crate::process::{self, INTERRUPT};
use crate::python;
use crate::text::text;

use super::cgroup::{LOCK_HELD, Root};
use super::files::{at, decoded, quoted, replace_file, sha256, unflushed};
use super::judging::{JUDGE_WAIT, Judges, Places, RECEIPT_BYTES, Sources, result, tree_sources};
use super::settings::{Judge, Settings};
use super::stopper::{self, POLL, STOP_WAIT, Stopper};
use super::sweep::{
    CHECKPOINT_BYTES, Fault, LINE_BYTES, OUTPUT_BYTES, Plan, Sweep, Swept, relative,
};

/// The variables of its own environment the harness passes to each campaign command, beside
/// `CAMPAIGN_CGROUP_ROOT`.
pub const ENVIRONMENT: [&str; 8] = [
    "HOME",
    "LANG",
    "LC_ALL",
    "LOGNAME",
    "PATH",
    "TMPDIR",
    "USER",
    "XDG_RUNTIME_DIR",
];

pub struct Start<'a> {
    /// The checkout's top, which holds `chaos/`. The harness resolves it once and runs each judge
    /// there. The caller must supply an absolute, resolved path when a `program` argument needs one.
    pub top: &'a Path,
    /// The run record uses `tool` as the key for `digest` in its `harness` object.
    pub tool: &'a str,
    pub digest: &'a str,
    pub judges: &'a [Judge<'a>],
    /// The program and the leading words that start a tool of this crate. The list is nonempty.
    pub program: &'a [OsString],
}

/// `OPTIONAL` lists the usage options in the order the script's argument reader prints them.
const OPTIONAL: [&str; 7] = [
    "[-h]",
    "[--control DEFECT]",
    "[--archive ARCHIVE]",
    "[--campaign CAMPAIGN]",
    "[--roots ROOTS]",
    "[--cgroup-root CGROUP_ROOT]",
    "[--dry-run]",
];
const POSITIONAL: [&str; 2] = ["scenario", "run-id"];
const PREFIX: &str = "usage: ";
const DESCRIPTION: &str = "Run one chaos scenario as one campaign sweep and judge it.";

/// Each option's invocation and help text, in the order the script's argument reader prints them.
const ROWS: [(&str, &str); 7] = [
    ("-h, --help", "show this help message and exit"),
    ("--control DEFECT", "run as a control of this defect"),
    (
        "--archive ARCHIVE",
        "the simulation archive that campaign sim archive wrote",
    ),
    ("--campaign CAMPAIGN", "the campaign binary"),
    (
        "--roots ROOTS",
        "the directory the new sweep root <roots>/<run-id> and the harness's directory \
         <roots>/<run-id>.harness are made in; neither may exist",
    ),
    (
        "--cgroup-root CGROUP_ROOT",
        "the delegated cgroup root; default: $CAMPAIGN_CGROUP_ROOT",
    ),
    (
        "--dry-run",
        "check the ledger, the scenario and the run id, then stop",
    ),
];

fn length(text: &str) -> i64 {
    i64::try_from(text.len()).unwrap_or(i64::MAX)
}

fn spaces(count: i64) -> String {
    " ".repeat(usize::try_from(count).unwrap_or(0))
}

/// `width` gives the columns the script's argument reader wraps at: the whole number above 0
/// that `COLUMNS` names in `environ`, read as the interpreter's `int` reads it and capped at
/// `i64::MAX`, else the columns of `terminal`, else 80; less 2.
fn width(environ: &Environ, terminal: Option<u16>) -> i64 {
    let named = environ::get(environ, "COLUMNS")
        .and_then(|value| integer(&locale::decode(value)).ok())
        .filter(|columns| *columns > Integer::from(0_u64));
    let columns = match named {
        Some(columns) => columns.to_string().parse().unwrap_or(i64::MAX),
        None => terminal.map_or(80, i64::from),
    };
    columns.saturating_sub(2)
}

/// `lines` wraps `parts` at `width` UTF-8 bytes, counting separators and the `indent` spaces;
/// a part wider than the line stands alone. With `opened`, the first line stands behind a prefix
/// of that length in place of its indent.
fn lines(parts: &[&str], indent: i64, opened: Option<i64>, width: i64) -> Vec<String> {
    let (mut lines, mut line) = (Vec::new(), Vec::<&str>::new());
    let mut used = opened.unwrap_or(indent).saturating_sub(1);
    let mut margin = if opened.is_some() { 0 } else { indent };
    for &part in parts {
        if used.saturating_add(1).saturating_add(length(part)) > width && !line.is_empty() {
            lines.push(format!("{}{}", spaces(margin), line.join(" ")));
            line.clear();
            used = indent.saturating_sub(1);
            margin = indent;
        }
        line.push(part);
        used = used.saturating_add(length(part)).saturating_add(1);
    }
    if !line.is_empty() {
        lines.push(format!("{}{}", spaces(margin), line.join(" ")));
    }
    lines
}

/// `usage` gives the usage block of `tool` as the script's argument reader wraps it at `width`
/// UTF-8 bytes: `usage` keeps the invocation on one line if it fits and otherwise wraps the
/// options after the tool name.
/// Positional parts start a new line unless the prefixed tool name exceeds three quarters of
/// `width` and all option and positional parts fit together on the next line.
fn usage(tool: &str, width: i64) -> String {
    let whole = [&[tool][..], &OPTIONAL, &POSITIONAL].concat().join(" ");
    let prefix = length(PREFIX);
    if prefix.saturating_add(length(&whole)) <= width {
        return format!("{PREFIX}{whole}");
    }
    let opened = prefix.saturating_add(length(tool));
    let wrapped = if opened.saturating_mul(4) <= width.saturating_mul(3) {
        let indent = opened.saturating_add(1);
        let first = [&[tool][..], &OPTIONAL].concat();
        let mut wrapped = lines(&first, indent, Some(prefix), width);
        wrapped.extend(lines(&POSITIONAL, indent, None, width));
        wrapped
    } else {
        let all = [&OPTIONAL[..], &POSITIONAL].concat();
        let mut wrapped = lines(&all, prefix, None, width);
        if wrapped.len() > 1 {
            wrapped = lines(&OPTIONAL, prefix, None, width);
            wrapped.extend(lines(&POSITIONAL, prefix, None, width));
        }
        wrapped.insert(0, tool.to_owned());
        wrapped
    };
    format!("{PREFIX}{}", wrapped.join("\n"))
}

/// `chunks` cuts `text`, ASCII words with one space between them, into the pieces the
/// interpreter's `textwrap` moves between lines: each space, and each word cut behind a hyphen
/// that follows two letters, or a letter, a hyphen and a letter, and stands ahead of two letters
/// or of a letter, a hyphen and a letter. An underscore counts as a letter.
fn chunks(text: &str) -> Vec<&str> {
    let letter = |byte: Option<&u8>| byte.is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_');
    let mut found = Vec::new();
    for (at, word) in text.split(' ').enumerate() {
        if at > 0 {
            found.push(" ");
        }
        let bytes = word.as_bytes();
        let behind = |cut: usize, back: usize| cut.checked_sub(back).and_then(|at| bytes.get(at));
        let mut start = 0;
        for cut in 1..bytes.len() {
            let hyphen = bytes[cut - 1] == b'-';
            let before = (letter(behind(cut, 2)) && letter(behind(cut, 3)))
                || (letter(behind(cut, 2))
                    && behind(cut, 3) == Some(&b'-')
                    && letter(behind(cut, 4)));
            let after = letter(bytes.get(cut))
                && (letter(bytes.get(cut + 1))
                    || (bytes.get(cut + 1) == Some(&b'-') && letter(bytes.get(cut + 2))));
            if hyphen && before && after {
                found.push(&word[start..cut]);
                start = cut;
            }
        }
        if start < word.len() {
            found.push(&word[start..]);
        }
    }
    found
}

/// `wrapped` uses `width` as the line length in bytes, as the interpreter's `textwrap` does: a
/// non-space chunk moves to the next line if it fits there but exceeds the remaining space. For a
/// chunk longer than `width`, `wrapped` takes as many bytes as fit on the line.
fn wrapped(text: &str, width: usize) -> Vec<String> {
    let mut chunks = chunks(text);
    chunks.reverse();
    let mut lines: Vec<String> = Vec::new();
    while !chunks.is_empty() {
        let mut line: Vec<&str> = Vec::new();
        let mut used = 0_usize;
        if chunks.last() == Some(&" ") && !lines.is_empty() {
            chunks.pop();
        }
        while let Some(&chunk) = chunks.last() {
            if used.saturating_add(chunk.len()) > width {
                break;
            }
            used = used.saturating_add(chunk.len());
            line.push(chunk);
            chunks.pop();
        }
        if let Some(chunk) = chunks.last_mut()
            && chunk.len() > width
        {
            let (head, tail) = chunk.split_at(width.saturating_sub(used));
            line.push(head);
            *chunk = tail;
        }
        if line.last() == Some(&" ") {
            line.pop();
        }
        if !line.is_empty() {
            lines.push(line.concat());
        }
    }
    lines
}

/// `help` returns `usage`, a blank line, and the formatted help sections. `width` sets the
/// wrapping width. The output ends with the last option's help.
fn help(usage: &str, width: i64) -> String {
    let position = width.saturating_sub(20).clamp(4, 24);
    let fill = |text: &str, indent: i64| {
        let columns = width.saturating_sub(indent).max(11);
        wrapped(text, usize::try_from(columns).unwrap_or(usize::MAX))
    };
    let mut help = format!(
        "{usage}\n\n{}\n\npositional arguments:\n  scenario\n  run-id\n\noptional arguments:",
        fill(DESCRIPTION, 0).join("\n")
    );
    for (invocation, text) in ROWS {
        let pad = position
            .saturating_sub(4)
            .saturating_sub(length(invocation));
        let mut opening = if pad >= 0 {
            format!("\n  {invocation}{}  ", spaces(pad))
        } else {
            format!("\n  {invocation}\n{}", spaces(position))
        };
        for line in fill(text, position) {
            help.push_str(&opening);
            help.push_str(&line);
            opening = format!("\n{}", spaces(position));
        }
    }
    help
}

const VALUE: Kind = Kind::Value {
    required: false,
    check: any,
};

const OPTIONS: [Opt; 9] = [
    Opt {
        names: &["scenario"],
        kind: Kind::Positional,
    },
    Opt {
        names: &["run-id"],
        kind: Kind::Positional,
    },
    Opt {
        names: &["--control"],
        kind: VALUE,
    },
    Opt {
        names: &["--archive"],
        kind: VALUE,
    },
    Opt {
        names: &["--campaign"],
        kind: VALUE,
    },
    Opt {
        names: &["--roots"],
        kind: VALUE,
    },
    Opt {
        names: &["--cgroup-root"],
        kind: VALUE,
    },
    Opt {
        names: &["--dry-run"],
        kind: Kind::Flag,
    },
    Opt {
        names: &["--help", "-h"],
        kind: Kind::Help,
    },
];

/// `run_scenario` writes the refusal text to `err` with the prefix `run_scenario: ` and returns 2.
struct Refused(Text);

fn failed(fault: impl Into<Fault>) -> Refused {
    Refused(text!("the harness failed: ", fault.into().shown()))
}

fn say(stream: &mut dyn Write, line: &Text) {
    let _ = stream.write(format!("{line}\n").as_bytes());
}

fn shown(path: &Path) -> Value {
    Value::String(decoded(path))
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn number(number: u64) -> Value {
    Value::Integer(Integer::from(number))
}

fn exit(code: Option<i32>) -> Value {
    let signed = |code: i32| Integer::from_digits(code < 0, &code.unsigned_abs().to_string());
    code.and_then(signed).map_or(Value::Null, Value::Integer)
}

/// Whether an entry stands at `path`. A path through a file or through a loop of links holds none.
fn taken(path: &Path) -> Result<bool, Refused> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) if matches!(error.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) => {
            Ok(false)
        }
        Err(error) => Err(failed(Fault::Named(error, quoted(path)))),
    }
}

fn executable(path: &Path) -> bool {
    let Ok(name) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `name` is NUL-terminated and outlives the call, which reads no other memory.
    let allowed = unsafe { libc::access(name.as_ptr(), libc::X_OK) } == 0;
    allowed && fs::metadata(path).is_ok_and(|status| status.is_file())
}

struct Recorded<'a> {
    start: &'a Start<'a>,
    cgroup_root: &'a Path,
    /// The replacements [`placed`] makes in the record.
    places: [(Text, Text); 3],
    started: String,
    environment: Vec<String>,
}

/// The members of the run record that the run's end sets. The first record holds the default.
#[derive(Default)]
struct End {
    sha256_after: Option<String>,
    source_sha256_after: Option<String>,
    deadline_fired: bool,
    signal: Option<i32>,
    error: Option<Text>,
    seconds: Option<Value>,
    complete: bool,
}

impl Recorded<'_> {
    fn record(&self, plan: &Plan, swept: &Swept, end: &End) -> Object {
        let settings = &plan.settings;
        let mode = if plan.defect.is_empty() {
            "live"
        } else {
            "control"
        };
        let texts =
            |texts: &[String]| Value::Array(texts.iter().map(|text| string(text)).collect());
        let optional = |value: &Option<Value>| value.clone().unwrap_or(Value::Null);
        let digest = |digest: &Option<String>| digest.as_deref().map_or(Value::Null, string);
        let mut harness = Object::new();
        harness.insert(self.start.tool, string(self.start.digest));
        let mut binary = Object::new();
        binary.insert("path", shown(&plan.campaign));
        binary.insert("sha256", string(&plan.binary));
        binary.insert("staged", shown(&plan.staged()));
        binary.insert("sha256_after", digest(&end.sha256_after));
        binary.insert("source_sha256_after", digest(&end.source_sha256_after));
        let mut constants = Object::new();
        constants.insert("stop_wait_s", number(STOP_WAIT.as_secs()));
        constants.insert("poll_s", Value::Float(POLL.as_secs_f64()));
        constants.insert("judge_wait_s", number(JUDGE_WAIT.as_secs()));
        constants.insert("receipt_bytes", number(RECEIPT_BYTES));
        constants.insert("checkpoint_bytes", number(CHECKPOINT_BYTES));
        constants.insert("line_bytes", number(LINE_BYTES));
        constants.insert("output_bytes", number(OUTPUT_BYTES));
        constants.insert("ledger_bytes", number(LEDGER_BYTES));
        let mut restored = Object::new();
        let left = swept.left_a_process.map_or(Value::Null, number);
        restored.insert("left_a_process", left);
        restored.insert("archive_verified", Value::Bool(swept.archive_verified));
        let cause = swept.cause.clone().map_or(Value::Null, Value::String);
        restored.insert("cause", cause);
        let mut listing = Object::new();
        for (profile, line) in &swept.listing {
            let line = line.as_ref().map_or(Value::Null, |line| line.value());
            listing.insert(profile.as_str(), line);
        }
        let mut commands = Object::new();
        for (name, argv) in &swept.commands {
            let words = argv.iter().map(|word| Value::String(locale::decode(word)));
            commands.insert(*name, Value::Array(words.collect()));
        }
        let mut runs = Object::new();
        for (profile, range) in &swept.runs {
            runs.insert(profile.as_str(), range.clone());
        }
        let mut record = Object::new();
        record.insert("schema", number(1));
        record.insert("run_id", string(&plan.run_id));
        record.insert("scenario", string(&settings.scenario));
        record.insert("scenario_row", string(&plan.scenario_row()));
        record.insert("mode", string(mode));
        record.insert("defect", string(&plan.defect));
        record.insert("campaign", string(&plan.run_id));
        record.insert("root", shown(&plan.root));
        record.insert("profiles", texts(&swept.profiles));
        record.insert("listing", Value::Object(listing));
        record.insert("counts", Value::Object(settings.counts.clone()));
        record.insert("workers", Value::Integer(settings.workers.clone()));
        record.insert("batch_s", Value::Integer(settings.batch_s.clone()));
        record.insert("for_s", Value::Integer(settings.for_s.clone()));
        record.insert("deadline_s", Value::Integer(settings.deadline_s.clone()));
        record.insert("archive", shown(&plan.archive));
        record.insert("system_build", string(&plan.system_build));
        record.insert("root_build", optional(&swept.root_build));
        let after = swept.archive_build_after.as_deref();
        record.insert("archive_build_after", after.map_or(Value::Null, string));
        record.insert("campaign_binary", Value::Object(binary));
        record.insert("harness", Value::Object(harness));
        record.insert("cgroup_root", shown(self.cgroup_root));
        record.insert("constants", Value::Object(constants));
        let version = env!("CARGO_PKG_VERSION");
        let interpreter = format!("{} {version}", self.start.tool);
        record.insert("interpreter", string(&interpreter));
        record.insert("started", string(&self.started));
        record.insert("commands", Value::Object(commands));
        record.insert("listing_exit", exit(swept.listing_exit));
        record.insert("sweep_exit", exit(swept.sweep_exit));
        record.insert("status_exit", exit(swept.status_exit));
        let refusal = swept.status_refusal.clone();
        record.insert("status_refusal", refusal.map_or(Value::Null, Value::String));
        record.insert("confirm_exit", exit(swept.confirm_exit));
        record.insert("confirm_dispatch", optional(&swept.confirm_dispatch));
        record.insert("findings_exit", exit(swept.findings_exit));
        record.insert("runs", Value::Object(runs));
        record.insert("restored", Value::Object(restored));
        record.insert("environment", texts(&self.environment));
        if let Some(elapsed) = &swept.sweep_elapsed_s {
            record.insert("sweep_elapsed_s", elapsed.clone());
        }
        record.insert("deadline_fired", Value::Bool(end.deadline_fired));
        record.insert("signal", exit(end.signal));
        let error = end.error.clone();
        record.insert("error", error.map_or(Value::Null, Value::String));
        record.insert("seconds", optional(&end.seconds));
        record.insert("complete", Value::Bool(end.complete));
        members(&record, &self.places)
    }
}

/// `placed` gives `value` with each text of `places` replaced by its second text, in every string
/// it holds.
fn placed(value: &Value, places: &[(Text, Text)]) -> Value {
    match value {
        Value::String(text) => Value::String(relative(text, places)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| placed(item, places)).collect())
        }
        Value::Object(object) => Value::Object(members(object, places)),
        other => other.clone(),
    }
}

/// For the run record's `error`, `error_of` applies `places` to `shown`, replaces each host value
/// by its word and keeps the first 2,000 code points of that text.
fn error_of(shown: &Text, places: &[(Text, Text)]) -> Text {
    let placed = relative(shown, places);
    cut(
        &Text::from(crate::hook::unhosted(&placed.to_string())),
        2000,
    )
}

fn members(object: &Object, places: &[(Text, Text)]) -> Object {
    let mut found = Object::new();
    for (name, value) in object.iter() {
        found.insert(name.clone(), placed(value, places));
    }
    found
}

fn written(record: &Object) -> String {
    let record = Value::Object(record.clone());
    format!("{}\n", json::indented_by_nonfinite(&record, 2))
}

/// `run_scenario` runs the harness as `start.tool` with `args` and the variables of `environ`, and
/// returns its exit: 2 for a refused argument, run id or ledger, a request for help and a run
/// record the harness could not finish or judge; 0 for a dry run the harness accepted; and for a
/// run its result, 3 when a judge left no receipt the harness accepts, else 1 when an invariant's
/// judge reports broken, else the largest judge code.
///
/// A process calls `run_scenario` once, from its only thread, with SIGXFSZ ignored
/// (`process::ignore_file_size_signal`). `run_scenario` records
/// stop signals in `process::INTERRUPT` and leaves SIGINT, SIGTERM and SIGHUP at their default
/// action once the last record is on file.
pub fn run_scenario(
    start: &Start<'_>,
    args: &[OsString],
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    run_scenario_on(start, args, environ, Streams::default(), out, err)
}

/// What a tool's root reads of its standard streams ahead of a run.
#[derive(Clone, Copy, Debug, Default)]
pub struct Streams {
    /// The columns of the terminal on standard output, which the usage and the help wrap for
    /// where `COLUMNS` names no whole number above 0.
    pub terminal: Option<u16>,
    /// Standard output was closed when the process started. The script's argument reader then
    /// writes its help on standard error.
    pub output_closed: bool,
    /// Standard error was closed when the process started. The script's argument reader then
    /// writes the usage block of a refused command line on standard output, without its error
    /// line.
    pub error_closed: bool,
}

/// [`run_scenario`] calls `run_scenario_on` with `Streams::default()`.
pub fn run_scenario_on(
    start: &Start<'_>,
    args: &[OsString],
    environ: &Environ,
    streams: Streams,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let host = Host {
        open: Root::open,
        sources: tree_sources,
        streams,
    };
    run_with(start, args, environ, &host, out, err)
}

struct Host {
    open: fn(&OsStr) -> Result<Root, Text>,
    sources: Sources,
    streams: Streams,
}

/// `run_under` is [`run_scenario`] with `open` opening the delegated cgroup root a name gives, for
/// which [`run_scenario`] passes [`Root::open`], and with `sources` reading each judge's sources
/// under the top, for which [`run_scenario`] passes [`tree_sources`].
pub fn run_under(
    start: &Start<'_>,
    args: &[OsString],
    environ: &Environ,
    open: fn(&OsStr) -> Result<Root, Text>,
    sources: Sources,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let host = Host {
        open,
        sources,
        streams: Streams::default(),
    };
    run_with(start, args, environ, &host, out, err)
}

fn run_with(
    start: &Start<'_>,
    args: &[OsString],
    environ: &Environ,
    host: &Host,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    match harness(start, args, environ, host, out, err) {
        Ok(code) => code,
        Err(Refused(line)) => {
            say(err, &text!("run_scenario: ", line));
            2
        }
    }
}

fn harness(
    start: &Start<'_>,
    args: &[OsString],
    environ: &Environ,
    host: &Host,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, Refused> {
    let tool = start.tool;
    let (open, sources, streams) = (host.open, host.sources, host.streams);
    let width = width(environ, streams.terminal);
    let usage = usage(tool, width);
    let help = help(&usage, width);
    let reader = Reader::new(tool, &usage, &help, Prefixes::Refuse, &OPTIONS);
    let put = |stream: &mut dyn Write, text: &[u8]| {
        let written = stream.write_all(text);
        written.and_then(|()| stream.flush())
    };
    let texts: Vec<Text> = args.iter().map(|arg| locale::argument(arg)).collect();
    let values = match reader.parse_decoded(&texts) {
        Parsed::Run(values) => values,
        Parsed::Help(text) => {
            let text = format!("{text}\n");
            return Ok(match (streams.output_closed, streams.error_closed) {
                (false, _) => match put(out, text.as_bytes()) {
                    Ok(()) => 2,
                    Err(error) => {
                        let _ = put(err, unflushed(&error).as_bytes());
                        120
                    }
                },
                (true, false) => put(err, text.as_bytes()).map_or(120, |()| 2),
                (true, true) => 2,
            });
        }
        Parsed::Refused { text, .. } => {
            let text = locale::backslashed(&text);
            return Ok(match (streams.error_closed, streams.output_closed) {
                (false, _) => put(err, &text).map_or(120, |()| 2),
                (true, false) => put(out, format!("{usage}\n").as_bytes()).map_or(120, |()| 2),
                (true, true) => 2,
            });
        }
    };
    let unencodable = |raised: crate::chaos_contract::python_text::Raised| {
        Refused(text!(
            "the harness failed: ",
            raised.class,
            ": ",
            raised.words
        ))
    };
    let given = |name: &str| values.get(name).filter(|value| !value.is_empty());
    let quoted = |text: &Text| crate::python::repr_3_9(&Value::String(text.clone()));
    let scenario = values.get("scenario").cloned().unwrap_or_default();
    let settings = Settings::read(start.top, &scenario, start.judges).map_err(Refused)?;
    let id = |text: &Text| {
        text.to_str()
            .filter(|text| is_name(text))
            .map(str::to_owned)
    };
    // `values` holds no run id where every word behind the positionals' `--` was a second `--`; the
    // script's id match then raises on its `None`.
    let Some(run_id) = values.get("run-id") else {
        let raised = "TypeError: expected string or bytes-like object";
        return Err(Refused(text!("the harness failed: ", raised)));
    };
    let Some(run_id) = id(run_id) else {
        let rule = " is no id: lowercase letters and digits joined by single hyphens";
        return Err(Refused(text!("run id ", quoted(run_id), rule)));
    };
    let control = given("--control");
    let Some(defect) = control.map_or(Some(String::new()), id) else {
        let rule = " is no profile name or label: lowercase letters and digits joined by single \
                    hyphens";
        let shown = control.map(quoted).unwrap_or_default();
        return Err(Refused(text!("defect ", shown, rule)));
    };
    let top = resolve(start.top).map_err(failed)?;
    let chaos = top.join("chaos");
    let (runs, receipts) = (chaos.join("runs"), chaos.join("receipts"));
    for (folder, name) in [(&runs, "runs"), (&receipts, "receipts")] {
        if fs::symlink_metadata(folder).is_ok_and(|status| status.is_symlink()) {
            let rule =
                " is a symbolic link: evidence and receipts are written inside the repository";
            return Err(Refused(text!("chaos/", name, rule)));
        }
    }
    let staging = receipts.join(format!(".{run_id}.staging"));
    let (receipts, evidence) = (receipts.join(&run_id), runs.join(&run_id));
    let places = [
        (&receipts, format!("chaos/receipts/{run_id}")),
        (&evidence, format!("chaos/runs/{run_id}")),
        (&staging, format!("chaos/receipts/.{run_id}.staging")),
    ];
    for (path, below) in &places {
        if taken(path)? {
            let head = text!("run id ", run_id, " names an earlier run: ");
            return Err(Refused(text!(head, below, " exists")));
        }
    }
    if values.flag("--dry-run") {
        let profiles = settings.profiles.join(",");
        let head = text!(settings.scenario, ": would sweep ", profiles);
        say(out, &text!(head, " into chaos/runs/", run_id));
        return Ok(0);
    }
    let (Some(archive), Some(campaign), Some(roots)) =
        (given("--archive"), given("--campaign"), given("--roots"))
    else {
        let rule = "a run needs --archive, --campaign and --roots";
        return Err(Refused(Text::from(rule)));
    };
    // The harness matches the script's `os.fsencode` behavior: if the locale codec cannot encode
    // a path, the harness rejects the path before resolution.
    let resolved = |path: &Text| {
        let path = locale::encode(path).map_err(unencodable)?;
        resolve(Path::new(&path)).map_err(failed)
    };
    let (archive, campaign, roots) = (resolved(archive)?, resolved(campaign)?, resolved(roots)?);
    if !fs::metadata(archive.join("build")).is_ok_and(|status| status.is_file()) {
        let rule = " holds no build record: --archive names what campaign sim archive wrote";
        return Err(Refused(text!(decoded(&archive), rule)));
    }
    if !executable(&campaign) {
        return Err(Refused(text!(decoded(&campaign), " is no executable file")));
    }
    if !fs::metadata(&roots).is_ok_and(|status| status.is_dir()) {
        return Err(Refused(Text::from("--roots names a directory")));
    }
    let beside = |place: &&Path| {
        let within = |path: &Path| path.parent().is_some_and(|held| held.starts_with(place));
        place.parent().is_some() && within(&archive) && within(&campaign)
    };
    let Some(place) = roots.parent().filter(beside).map(Path::to_owned) else {
        let rule = "--archive and --campaign name entries of the directory that holds --roots: the \
                    run record names each path relative to it";
        return Err(Refused(Text::from(rule)));
    };
    let named = given("--cgroup-root").map(locale::encode).transpose();
    let named = named.map_err(unencodable)?;
    let named = named.or_else(|| environ::get(environ, "CAMPAIGN_CGROUP_ROOT").cloned());
    let cgroup = open(&named.unwrap_or_default()).map_err(Refused)?;
    let root = roots.join(&run_id);
    let scratch = roots.join(format!("{run_id}.harness"));
    if taken(&root)? || taken(&scratch)? {
        let head = text!(
            "the sweep root ",
            decoded(&root),
            " or the harness's directory ",
            decoded(&scratch)
        );
        return Err(Refused(text!(head, " exists: a run sweeps a new root")));
    }
    let digests = sha256(&archive.join("build")).and_then(|build| Ok((build, sha256(&campaign)?)));
    let (system_build, binary) = digests.map_err(|error| {
        let head = "cannot read the archive, the campaign binary or the harness: ";
        Refused(text!(head, error.words()))
    })?;
    let plan = Plan {
        run_id,
        defect,
        settings,
        archive,
        campaign,
        root,
        scratch,
        out: evidence,
        system_build,
        binary,
    };
    let run = Run {
        start,
        top: &top,
        place: &place,
        environ,
        plan: &plan,
        cgroup: &cgroup,
        sources,
        receipts: &receipts,
        staging: &staging,
    };
    run.run(out, err)
}

struct Run<'a> {
    start: &'a Start<'a>,
    top: &'a Path,
    /// The campaign's directory, which holds the archive, the campaign binary and the roots.
    place: &'a Path,
    environ: &'a Environ,
    plan: &'a Plan,
    cgroup: &'a Root,
    sources: Sources,
    receipts: &'a Path,
    staging: &'a Path,
}

impl Run<'_> {
    fn run(&self, out: &mut dyn Write, err: &mut dyn Write) -> Result<u8, Refused> {
        let plan = self.plan;
        let handled = process::handled_set();
        process::mask(libc::SIG_BLOCK, &handled).map_err(failed)?;
        let unblocked = |refusal: Refused| {
            let _ = process::mask(libc::SIG_UNBLOCK, &handled);
            refusal
        };
        let above = |path: &Path| path.parent().unwrap_or(path).to_owned();
        let fresh = |path: &Path| match fs::create_dir(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                at(fs::create_dir_all(above(path)), &above(path))?;
                at(fs::create_dir(path), path)
            }
            made => at(made, path),
        };
        let made = fresh(self.receipts)
            .and_then(|()| fresh(&plan.out))
            .and_then(|()| {
                let scratch = fs::DirBuilder::new().mode(0o700).create(&plan.scratch);
                at(scratch, &plan.scratch)
            });
        made.map_err(|fault| {
            let rule = " names an earlier run or its directories cannot be made: ";
            unblocked(Refused(text!("run id ", plan.run_id, rule, fault.words())))
        })?;
        let kept = |name: &&str| {
            Some((
                OsString::from(name),
                environ::get(self.environ, name)?.clone(),
            ))
        };
        let mut child: Environ = ENVIRONMENT.iter().filter_map(kept).collect();
        let root = self.cgroup.path().as_os_str().to_owned();
        child.push((OsString::from("CAMPAIGN_CGROUP_ROOT"), root));
        let named = |(name, _): &(OsString, OsString)| name.to_string_lossy().into_owned();
        let mut environment: Vec<String> = child.iter().map(named).collect();
        environment.sort();
        let below = |path: &Path| (text!(decoded(path), "/"), Text::new());
        let cgroup = self.cgroup.path();
        let group = Path::new(cgroup.file_name().unwrap_or_default());
        let recorded = Recorded {
            start: self.start,
            cgroup_root: cgroup,
            places: [
                (decoded(cgroup), decoded(group)),
                below(self.place),
                below(self.top),
            ],
            started: stamp_now(),
            environment,
        };
        let mut swept = Swept {
            profiles: plan.settings.profiles.clone(),
            ..Swept::default()
        };
        let clock = Instant::now();
        let mut stopper = Stopper::new(&INTERRUPT, &plan.settings.deadline_s);
        let record = plan.out.join("run.json");
        let first = written(&recorded.record(plan, &swept, &End::default()));
        replace_file(&record, &first).map_err(|fault| {
            let head = text!("cannot write chaos/runs/", plan.run_id, "/run.json: ");
            unblocked(Refused(text!(head, fault.words())))
        })?;
        process::install_handlers()
            .and_then(|()| stopper::record_last())
            .map_err(failed)?;
        let mut counted = BTreeSet::new();
        let mut end = End::default();
        let mut sweep = Sweep {
            plan,
            stopper: &mut stopper,
            environ: &child,
            cgroup: self.cgroup,
            counted: &mut counted,
            places: &recorded.places,
        };
        let complete = sweep.run(&mut swept).and_then(|complete| {
            let (staged, source) = (sha256(&plan.staged())?, sha256(&plan.campaign)?);
            let unchanged = staged == plan.binary && source == plan.binary;
            (end.sha256_after, end.source_sha256_after) = (Some(staged), Some(source));
            if let Some(made) = swept.left_a_process.take() {
                let others = self.cgroup.elsewhere(&counted)?;
                swept.left_a_process = Some(made.saturating_add(others));
            }
            Ok(complete && unchanged)
        });
        let mut notes = Vec::new();
        if swept
            .cause
            .as_ref()
            .is_some_and(|cause| *cause == LOCK_HELD)
        {
            notes.push((2, text!("run_scenario: ", LOCK_HELD)));
        }
        let complete = complete.unwrap_or_else(|fault| {
            let shown = fault.shown();
            let early = cut(&shown, 2000);
            notes.push((2, text!("run_scenario: the run stopped early: ", early)));
            end.error = Some(error_of(&shown, &recorded.places));
            false
        });
        process::mask(libc::SIG_BLOCK, &handled).map_err(failed)?;
        let seconds = Value::Float(clock.elapsed().as_secs_f64());
        end.deadline_fired = stopper.deadline_fired();
        end.signal = stopper.signal();
        end.seconds = Some(python::round(&seconds, 3).unwrap_or(seconds));
        end.complete = complete && !stopper.stopped();
        let reason = stopper.reason().map(|reason| (2, Text::from(reason)));
        let last = recorded.record(plan, &swept, &end);
        let replaced = replace_file(&record, &written(&last));
        process::child_defaults(&handled).map_err(failed)?;
        replaced.map_err(failed)?;
        let mut binding = Object::new();
        for name in [
            "scenario",
            "mode",
            "defect",
            "system_build",
            "harness",
            "run_id",
            "started",
        ] {
            let absent = || failed(Fault::Shape("KeyError", Text::from(name)));
            binding.insert(name, last.get(name).cloned().ok_or_else(absent)?);
        }
        let judges = Judges {
            top: self.top,
            program: self.start.program,
            table: self.start.judges,
            sources: self.sources,
            environ: self.environ,
            wait: JUDGE_WAIT,
        };
        let places = Places {
            evidence: &plan.out,
            staging: self.staging,
            receipts: self.receipts,
            scratch: &plan.scratch,
        };
        let judged = judges.judge_all(&plan.settings.rows, &binding, &places);
        let (codes, said) = judged.map_err(failed)?;
        for (stream, line) in reason.into_iter().chain(notes).chain(said) {
            say(if stream == 1 { &mut *out } else { &mut *err }, &line);
        }
        for (name, code) in &codes {
            let undecided = "no receipt: the judge decided nothing";
            let outcome = code.map_or(undecided, Code::word);
            say(out, &text!(name, ": ", outcome));
        }
        Ok(result(&plan.settings.scenario, &codes))
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
