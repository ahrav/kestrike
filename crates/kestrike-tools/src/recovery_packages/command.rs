//! One library entry serves the recovery packages' commands `check` and `judge`. [`command`] parses its
//! arguments before reading any file, reads the manifest and, for `judge`, the campaign, judges the
//! campaign, and writes the receipt to the path that `--output` names or to standard output. It returns
//! 0, 1, 2 or 120.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use super::{check, judge, parse};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any};
use crate::hardware_lane::judge_profile;
use crate::hit_gate::{self, Form, MANIFEST, Refusal};
use crate::json::{Object, Value};
use crate::judges;
use crate::python::hexdigest;
use crate::stream::Unbuffered;
use crate::text::{Text, text};

const TOOL: &str = "recovery-packages";
const STREAM_FAILED: u8 = 120;

const USAGE: &str = "usage: recovery-packages [-h] {check,judge} ...";
const HELP: &str = concat!(
    "usage: recovery-packages [-h] {check,judge} ...\n\n",
    "Judge the controller-reset package and the process-kill control of the reboot\n",
    "package.\n\n",
    "positional arguments:\n",
    "  {check,judge}\n\n",
    "optional arguments:\n",
    "  -h, --help     show this help message and exit\n",
);
const CHECK_USAGE: &str = "usage: recovery-packages check [-h] [--manifest MANIFEST]";
const CHECK_HELP: &str = concat!(
    "usage: recovery-packages check [-h] [--manifest MANIFEST]\n\n",
    "optional arguments:\n",
    "  -h, --help           show this help message and exit\n",
    "  --manifest MANIFEST\n",
);
const JUDGE_USAGE: &str = concat!(
    "usage: recovery-packages judge [-h] [--manifest MANIFEST] --campaign CAMPAIGN\n",
    "                               [--output OUTPUT]",
);
const JUDGE_HELP: &str = concat!(
    "usage: recovery-packages judge [-h] [--manifest MANIFEST] --campaign CAMPAIGN\n",
    "                               [--output OUTPUT]\n\n",
    "optional arguments:\n",
    "  -h, --help           show this help message and exit\n",
    "  --manifest MANIFEST\n",
    "  --campaign CAMPAIGN\n",
    "  --output OUTPUT\n",
);

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
const MANIFEST_ROW: Opt = value(&["--manifest"], false);
const CHECK: [Opt; 2] = [HELP_ROW, MANIFEST_ROW];
const JUDGE: [Opt; 4] = [
    HELP_ROW,
    MANIFEST_ROW,
    value(&["--campaign"], true),
    value(&["--output"], false),
];

const fn value(names: &'static [&'static str], required: bool) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required,
            check: any,
        },
    }
}

/// `run` returns 0 for help and `check`, 0 or 1 by the receipt's `credited` for `judge`, 2 for a usage
/// fault or a refusal, and 120 for a failed write to either stream. `top` locates the default manifest.
/// Under SIGXFSZ's default action, a write to a standard stream past the soft file size limit ends the
/// process.
///
/// `check` parses one JSON document, the manifest; `judge` parses the manifest, the campaign and the
/// receipt of each run whose read succeeds, 66 documents at most. Each parse takes an integer token
/// of at most [`json::MAX_INTEGER_DIGITS`](crate::json::MAX_INTEGER_DIGITS) digits, 4,300, where the script takes one up to the limit
/// that `PYTHONINTMAXSTRDIGITS` or `-X int_max_str_digits` sets for its interpreter, so under
/// another limit either side refuses a document the other reads. Each parse reads nesting up to
/// [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels, where the script refuses a document once its nesting reaches the
/// interpreter's recursion limit. With Python 3.9's default limit of 1,000, JSON nesting reaches
/// that limit a few levels short of 1,000. `run` writes each stream's text as UTF-8 bytes, where the
/// script encodes it through the stream's encoding (`PYTHONIOENCODING`, the locale), with
/// `backslashreplace` on standard error. The usage and help texts use a fixed 80-column layout; the
/// script wraps the usage, the description and each option's help at the width that `COLUMNS` or its
/// terminal gives.
///
/// `judge` opens each receipt the campaign names and the two raw artifacts [`super::admit`] derives
/// from it by name, and follows a link at each name. The starter must trust every directory those
/// paths lead through.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    command(
        top,
        args,
        &mut Unbuffered(stdout.as_fd()),
        &mut Unbuffered(stderr.as_fd()),
    )
}

#[derive(Clone, Copy)]
enum Operation {
    Check,
    Judge,
}

const OPERATIONS: [(&str, Operation); 2] =
    [("check", Operation::Check), ("judge", Operation::Judge)];

fn reader(operation: Operation) -> Reader<'static> {
    match operation {
        Operation::Check => Reader::new(
            "recovery-packages check",
            CHECK_USAGE,
            CHECK_HELP,
            Prefixes::Select,
            &CHECK,
        ),
        Operation::Judge => Reader::new(
            "recovery-packages judge",
            JUDGE_USAGE,
            JUDGE_HELP,
            Prefixes::Select,
            &JUDGE,
        ),
    }
}

fn command(top: &Path, args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let words = OPERATIONS.map(|(word, operation)| Word {
        word,
        reader: reader(operation),
    });
    let (printed, exit) = match Commands::new(TOOL, USAGE, HELP, &words).parse(args) {
        Parsed::Help(text) => (Some(text), 0),
        Parsed::Refused { code, text } => {
            return written(err, &text).map_or(STREAM_FAILED, |()| code);
        }
        Parsed::Run((at, values)) => match commanded(top, OPERATIONS[at].1, &values) {
            Ok(done) => done,
            Err(refusal) => return refused(err, &refusal),
        },
    };
    match printed.map_or(Ok(()), |printed| written(out, &printed)) {
        Ok(()) => exit,
        Err(error) => {
            let line = format!("{TOOL}: standard output: {error}\n");
            let _ = written(err, &line);
            STREAM_FAILED
        }
    }
}

fn commanded(
    top: &Path,
    operation: Operation,
    values: &Values,
) -> Result<(Option<String>, u8), Refusal> {
    let manifest = values
        .get("--manifest")
        .map_or_else(|| top.join(MANIFEST), PathBuf::from);
    let (document, digest) = hit_gate::read_document(&manifest, Form::Text)?;
    match operation {
        Operation::Check => checked(&document),
        Operation::Judge => judged(values, &document, digest),
    }
}

fn checked(document: &Value) -> Result<(Option<String>, u8), Refusal> {
    let open = check(document)?;
    let mut printed = Object::new();
    printed.insert(
        "open",
        Value::Array(open.into_iter().map(Value::String).collect()),
    );
    let text = hit_gate::render(&Value::Object(printed))?;
    Ok((Some(text), 0))
}

fn judged(
    values: &Values,
    document: &Value,
    digest: String,
) -> Result<(Option<String>, u8), Refusal> {
    let campaign = PathBuf::from(
        values
            .get("--campaign")
            .ok_or_else(|| Refusal::fault(Text::from("judge holds no --campaign value")))?,
    );
    let data = hit_gate::read_file(&campaign, Form::Text, &Text::from("campaign"), None)?;
    let parsed = parse(&data, &text!("campaign ", campaign.as_os_str()))?;
    let campaign_sha256 = Text::from(hexdigest(&data));
    drop(data);
    let judge_sha256 = judges::digest("recovery_packages")
        .ok_or_else(|| Refusal::fault(Text::from("the judge recovery_packages has no digest")))?;
    let receipt = judge(
        document,
        &Text::from(digest),
        &parsed,
        &lane,
        Some(&campaign_sha256),
        &Text::from(judge_sha256),
    )?;
    let text = hit_gate::render(&receipt)?;
    // The command prints the receipt when `--output` is omitted, empty, or exactly `--`.
    match values
        .get("--output")
        .filter(|path| !path.is_empty() && *path != "--")
    {
        Some(path) => {
            hit_gate::write_receipt(Path::new(path), &text)?;
            Ok((None, exit(&receipt)))
        }
        None => Ok((Some(text), exit(&receipt))),
    }
}

fn lane(
    platforms: &Value,
    profile_name: &Text,
    profile: &Value,
    receipts: &[Value],
    manifest_sha256: &Text,
    revision: &Text,
) -> Result<Vec<Text>, Text> {
    judge_profile(
        platforms,
        profile_name,
        profile,
        receipts,
        manifest_sha256,
        Some(revision),
    )
}

fn exit(receipt: &Value) -> u8 {
    match receipt {
        Value::Object(members) if matches!(members.get("credited"), Some(Value::Bool(true))) => 0,
        _ => 1,
    }
}

fn written(stream: &mut dyn Write, text: &str) -> io::Result<()> {
    stream.write_all(text.as_bytes())?;
    stream.flush()
}

/// `refused` writes the refusal line of `refusal` to `err` and returns 2, or 120 where a write or the
/// flush fails. The line of [`Refusal::unfit`] is fixed text, for which `refused` itself asks nothing
/// of the allocator. [`Refusal::line_to`] writes every other line: by one `write_all` where the
/// line's bytes find room, and in pieces, with no further request of the allocator, where they find
/// none. A stream that takes every byte takes the same bytes either way.
fn refused(err: &mut dyn Write, refusal: &Refusal) -> u8 {
    let wrote = if refusal.is_unfit() {
        written(err, "recovery-packages: refused: \n")
    } else {
        refusal.line_to(err, TOOL)
    };
    wrote.map_or(STREAM_FAILED, |()| 2)
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
