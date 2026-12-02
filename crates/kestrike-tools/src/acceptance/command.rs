//! One library entry serves acceptance's commands `check` and `judge`. [`command`] parses its
//! arguments before any read; builds the acceptance context over the manifest, the catalog, the
//! records, the Quint manifest and the sizing worksheet; reads and parses the acceptance record; and
//! for `judge` reads and parses the inputs file and judges it through [`ExistingJudges`]. It writes
//! each command's text once, behind every read and check, and returns 0, 1, 2 or 120.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};

use super::{
    Digests, ExistingJudges, LANE_TIMEOUT, LaneAdapter, QUINT, RECORD, check, context, judge,
};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any};
use crate::hardware_lane::profile_lane;
use crate::hit_gate::{self, Form, MANIFEST, OBLIGATIONS, Refusal};
use crate::json::{self, Object, Value};
use crate::judges;
use crate::measurement_frame::{RECORDS_PATH, Sources, checkout_sources};
use crate::python::hexdigest;
use crate::sizing_worksheet::{COUNTS, Constants, WORKSHEET};
use crate::text::{self, Text, text};

const TOOL: &str = "acceptance";
const STREAM_FAILED: u8 = 120;
const VERIFIER: &str = "scripts/verify-receipts.py";

const USAGE: &str = "usage: acceptance [-h] {check,judge} ...";
const HELP: &str = concat!(
    "usage: acceptance [-h] {check,judge} ...\n\n",
    "Assemble warm-recovery acceptance by class and evidence kind.\n\n",
    "positional arguments:\n",
    "  {check,judge}\n\n",
    "optional arguments:\n",
    "  -h, --help     show this help message and exit\n",
);
const CHECK_USAGE: &str = concat!(
    "usage: acceptance check [-h] [--record RECORD] [--records RECORDS] [--manifest MANIFEST] ",
    "[--obligations OBLIGATIONS]",
);
const CHECK_HELP: &str = concat!(
    "usage: acceptance check [-h] [--record RECORD] [--records RECORDS] [--manifest MANIFEST] ",
    "[--obligations OBLIGATIONS]\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --record RECORD\n",
    "  --records RECORDS\n",
    "  --manifest MANIFEST\n",
    "  --obligations OBLIGATIONS\n",
);
const JUDGE_USAGE: &str = concat!(
    "usage: acceptance judge [-h] [--record RECORD] [--records RECORDS] [--manifest MANIFEST] ",
    "[--obligations OBLIGATIONS] --inputs INPUTS [--output OUTPUT]",
);
const JUDGE_HELP: &str = concat!(
    "usage: acceptance judge [-h] [--record RECORD] [--records RECORDS] [--manifest MANIFEST] ",
    "[--obligations OBLIGATIONS] --inputs INPUTS [--output OUTPUT]\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --record RECORD\n",
    "  --records RECORDS\n",
    "  --manifest MANIFEST\n",
    "  --obligations OBLIGATIONS\n",
    "  --inputs INPUTS\n",
    "  --output OUTPUT\n",
);

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
const CHECK: [Opt; 5] = [
    HELP_ROW,
    optional(&["--record"]),
    optional(&["--records"]),
    optional(&["--manifest"]),
    optional(&["--obligations"]),
];
const JUDGE: [Opt; 7] = [
    HELP_ROW,
    optional(&["--record"]),
    optional(&["--records"]),
    optional(&["--manifest"]),
    optional(&["--obligations"]),
    Opt {
        names: &["--inputs"],
        kind: Kind::Value {
            required: true,
            check: any,
        },
    },
    optional(&["--output"]),
];

const fn optional(names: &'static [&'static str]) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required: false,
            check: any,
        },
    }
}

/// `run` builds the `Sources` of the checkout at `top` from the process's environment and runs
/// [`command`] for `args`, the arguments behind the program's name, on the resolved top, with the
/// process's standard output and standard error. Where `top` does not resolve, `run` writes the refusal
/// line to standard error and returns 2 where that write succeeds.
///
/// The caller trusts the checkout at `top`: the checks build the lister from it with Cargo and start
/// the lister, the Python command and Git's listing of the tracked files there, and `judge` starts the
/// Python command on the checkout's `scripts/verify-receipts.py` for each lane, each child under its
/// limit. The caller also trusts the acceptance record, the inputs file and each path the inputs file
/// names, which the judges read with the caller's authority, and the parent directory of `judge`'s
/// `--output` path and each directory above it, since [`hit_gate::write_receipt`] resolves that path by
/// name at each step. The caller ensures that `run` is each child's only waiter until it reaps the
/// child, that SIGCHLD stays at its default disposition or at a handler without `SA_NOCLDWAIT`, and
/// that SIGPIPE stays ignored.
///
/// For each lane, as [`LaneAdapter::lane`] states, the caller keeps every other writer out of the
/// evidence tree, bounds the tree's bytes and the time a listing takes, and keeps the verifier, the
/// catalog and the Quint manifest unchanged. The lane's limit of [`LANE_TIMEOUT`] counts on
/// [`std::time::Instant`] from the return of the spawn to the end of both output streams and the exit;
/// at the limit SIGKILL reaches the child's PID alone and the wait that follows has no bound, so `judge`
/// has no bound on its run. The caller keeps each judge's result within [`json::MAX_DEPTH`] levels:
/// `judge` and the receipt's render copy, digest and write a result by recursion, once per level.
///
/// `run` returns 120 when a write to a standard stream returns an error. A write to a standard stream
/// past the soft file size limit returns `EFBIG` where the process catches SIGXFSZ with the handler of
/// [`crate::stream::catch_file_size_signal`]; under SIGXFSZ's default action that write ends the
/// process. The receipt write compares the text with that limit before its first byte and refuses a
/// longer text, which `run` reports with exit 2.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let (mut out, mut err) = (Standard(stdout.as_fd()), Standard(stderr.as_fd()));
    match checkout_sources(top, std::env::vars_os().collect()) {
        Ok(mut sources) => {
            let root = sources.root().to_path_buf();
            command(&root, args, &mut sources, &mut out, &mut err)
        }
        Err(error) => refused(&mut err, &unresolved(top, &error)),
    }
}

/// `unresolved` escapes each unprintable character of `error`'s text, so the refusal is one line.
fn unresolved(top: &Path, error: &io::Error) -> Refusal {
    Refusal::fault(text!(
        "the checkout ",
        Text::from_os(top.as_os_str()).repr(),
        " does not resolve: ",
        text::escaped(&error.to_string())
    ))
}

/// `Standard` writes each slice to a fresh duplicate of a standard stream's descriptor, so a write to
/// a descriptor opened for reading returns `EBADF`. Where the descriptor is closed, `Standard` takes
/// every byte.
struct Standard<'fd>(BorrowedFd<'fd>);

impl Write for Standard<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.0.try_clone_to_owned() {
            Ok(owned) => File::from(owned).write(bytes),
            Err(error) if error.raw_os_error() == Some(libc::EBADF) => Ok(bytes.len()),
            Err(error) => Err(error),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `command` parses `args` before any read, then builds the acceptance context, reads the record and,
/// for `judge`, the inputs file, under `top` or the paths `args` names, and runs the command over
/// `sources`. After all reads and checks, `command` calls `written` once for text destined for `out`.
/// `judge` writes its receipt to `out` when `--output` is absent, empty or `--`, and to the named
/// path otherwise.
///
/// `command` returns 0 for help or successful `check` output, the receipt's exit code for `judge`, 2
/// for a usage error or refusal reported on `err`, and 120 if a write or flush on `out` or `err`
/// fails.
fn command(
    top: &Path,
    args: &[OsString],
    sources: &mut Sources,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let words = [
        Word {
            word: "check",
            reader: Reader::new(
                "acceptance check",
                CHECK_USAGE,
                CHECK_HELP,
                Prefixes::Select,
                &CHECK,
            ),
        },
        Word {
            word: "judge",
            reader: Reader::new(
                "acceptance judge",
                JUDGE_USAGE,
                JUDGE_HELP,
                Prefixes::Select,
                &JUDGE,
            ),
        },
    ];
    let (printed, code) = match Commands::new(TOOL, USAGE, HELP, &words).parse(args) {
        Parsed::Help(text) => (text, 0),
        Parsed::Refused { code, text } => {
            return written(err, &text).map_or(STREAM_FAILED, |()| code);
        }
        Parsed::Run((word, values)) => match commanded(top, words[word].word, &values, sources) {
            Ok((Some(printed), code)) => (printed, code),
            Ok((None, code)) => return code,
            Err(refusal) => return refused(err, &refusal),
        },
    };
    match written(out, &printed) {
        Ok(()) => code,
        Err(error) => {
            let line = format!("{TOOL}: standard output: {error}\n");
            let _ = written(err, &line);
            STREAM_FAILED
        }
    }
}

/// `commanded` returns the command's text, or `None` after writing a receipt to `--output`, with the
/// command's exit code. `commanded` loads the context, then reads and parses the record under
/// `acceptance record`. Only `judge` then reads and parses the inputs file. Context refusals take
/// precedence over record refusals, which take precedence over inputs file refusals. The record and
/// inputs file digests come from the bytes that `commanded` parses. When writing a receipt to
/// `--output`, `commanded` calls `exit` after `write_receipt` succeeds and propagates any write
/// refusal.
fn commanded(
    top: &Path,
    word: &str,
    values: &Values,
    sources: &mut Sources,
) -> Result<(Option<String>, u8), Refusal> {
    let path = |name: &str, default: &str| {
        values
            .get(name)
            .map_or_else(|| top.join(default), PathBuf::from)
    };
    let (ctx, log) = context(
        sources,
        &path("--manifest", MANIFEST),
        &path("--obligations", OBLIGATIONS),
        &path("--records", RECORDS_PATH),
        &top.join(QUINT),
        &top.join(WORKSHEET),
    )?;
    let what = Text::from("acceptance record");
    let data = hit_gate::read_file(&path("--record", RECORD), Form::Text, &what, None)?;
    let record = hit_gate::parse(&data, &what)?;
    match word {
        "check" => {
            let (gates, unrun) = check(&record, &ctx)?;
            let mut printed = Object::new();
            printed.insert("gates", texts(gates));
            printed.insert("unrun", texts(unrun));
            for key in ["assumptions", "excluded"] {
                printed.insert(key, member(&record, key)?);
            }
            let mut text = json::indented_in_order_by(&Value::Object(printed), 1);
            text.push('\n');
            return Ok((Some(text), 0));
        }
        "judge" => {}
        other => unreachable!("the reader returns a word of `command`'s table, not {other}"),
    }
    let what = Text::from("inputs file");
    let given = values
        .get("--inputs")
        .expect("the reader requires `--inputs` of `judge`");
    let raw = hit_gate::read_file(Path::new(given), Form::Text, &what, None)?;
    let inputs = hit_gate::parse(&raw, &what)?;
    let (record_sha256, inputs_sha256) =
        (Text::from(hexdigest(&data)), Text::from(hexdigest(&raw)));
    drop((data, raw));
    let digests = Digests {
        packages: digest("recovery_packages")?,
        frame: digest("measurement_frame")?,
        worksheet: digest("sizing_worksheet")?,
    };
    let judge_sha256 = digest("acceptance")?;
    let adapter = LaneAdapter {
        interpreter: PathBuf::from(sources.python()),
        verifier: top.join(VERIFIER),
        catalog: top.join(OBLIGATIONS),
        quint: top.join(QUINT),
        top: top.to_path_buf(),
        limit: LANE_TIMEOUT,
        pinned: [Text::from(""), Text::from("")],
        environ: sources.environ().clone(),
    };
    let mut constants = Constants::new();
    let mut judges = ExistingJudges::new(
        &ctx,
        &log,
        sources,
        &profile_lane,
        adapter,
        digests,
        &mut constants,
        &COUNTS,
    );
    let receipt = Value::Object(judge(
        &record,
        &inputs,
        &ctx,
        &mut judges,
        &record_sha256,
        &inputs_sha256,
        &judge_sha256,
    )?);
    let text = hit_gate::render(&receipt);
    match values.get("--output") {
        Some(output) if !output.is_empty() && output != OsStr::new("--") => {
            hit_gate::write_receipt(Path::new(output), &text)?;
            Ok((None, exit(&receipt)))
        }
        _ => Ok((Some(text), exit(&receipt))),
    }
}

fn texts(items: Vec<Text>) -> Value {
    Value::Array(items.into_iter().map(Value::String).collect())
}

/// `member` copies the record's member `key`, which a record that passes [`check`] holds.
fn member(record: &Value, key: &str) -> Result<Value, Refusal> {
    match record {
        Value::Object(members) => members.get(key).cloned(),
        _ => None,
    }
    .ok_or_else(|| Refusal::fault(text!("the acceptance record holds no ", key)))
}

fn exit(receipt: &Value) -> u8 {
    match receipt {
        Value::Object(members) if matches!(members.get("accepted"), Some(Value::Bool(true))) => 0,
        _ => 1,
    }
}

/// `digest` returns the judge's build-time digest, or a fault for an unknown `name`.
fn digest(name: &str) -> Result<Text, Refusal> {
    judges::digest(name)
        .map(Text::from)
        .ok_or_else(|| Refusal::fault(text!("no judge is named ", name)))
}

fn written(stream: &mut dyn Write, text: &str) -> io::Result<()> {
    stream.write_all(text.as_bytes())?;
    stream.flush()
}

/// `refused` writes the refusal line of `refusal` to `err` and returns 2, or 120 where the write fails.
fn refused(err: &mut dyn Write, refusal: &Refusal) -> u8 {
    let line = format!("{TOOL}: refused: {refusal}\n");
    written(err, &line).map_or(STREAM_FAILED, |()| 2)
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
