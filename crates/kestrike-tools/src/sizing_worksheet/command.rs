//! One library entry serves the sizing worksheet's commands `check` and `evaluate`. [`command`]
//! parses its arguments before any read; reads the inputs file for `evaluate`, then the worksheet, the
//! records and the manifest, in that order; runs the frame's check and the worksheet's rules over one
//! `Sources`; and writes each command's text once, behind every read and check. It returns 0, 2 or
//! 120.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};

use super::{COUNTS, Constants, Judges, WORKSHEET, check, evaluate};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any};
use crate::hit_gate::{self, Form, MANIFEST, Refusal};
use crate::json::{Object, Value};
use crate::judges;
use crate::measurement_frame::{self, RECORDS_PATH, Sources, checkout_sources};
use crate::python::hexdigest;
use crate::text::{self, Text, text};

const TOOL: &str = "sizing-worksheet";
const STREAM_FAILED: u8 = 120;

const USAGE: &str = "usage: sizing-worksheet [-h] {check,evaluate} ...";
const HELP: &str = concat!(
    "usage: sizing-worksheet [-h] {check,evaluate} ...\n\n",
    "Check and evaluate the shared-volume warm-recovery worksheet.\n\n",
    "positional arguments:\n",
    "  {check,evaluate}\n\n",
    "optional arguments:\n",
    "  -h, --help        show this help message and exit\n",
);
const CHECK_USAGE: &str = concat!(
    "usage: sizing-worksheet check [-h] [--worksheet WORKSHEET] [--records RECORDS] ",
    "[--manifest MANIFEST]",
);
const CHECK_HELP: &str = concat!(
    "usage: sizing-worksheet check [-h] [--worksheet WORKSHEET] [--records RECORDS] ",
    "[--manifest MANIFEST]\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --worksheet WORKSHEET\n",
    "  --records RECORDS\n",
    "  --manifest MANIFEST\n",
);
const EVALUATE_USAGE: &str = concat!(
    "usage: sizing-worksheet evaluate [-h] [--worksheet WORKSHEET] [--records RECORDS] ",
    "[--manifest MANIFEST] --inputs INPUTS [--output OUTPUT]",
);
const EVALUATE_HELP: &str = concat!(
    "usage: sizing-worksheet evaluate [-h] [--worksheet WORKSHEET] [--records RECORDS] ",
    "[--manifest MANIFEST] --inputs INPUTS [--output OUTPUT]\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --worksheet WORKSHEET\n",
    "  --records RECORDS\n",
    "  --manifest MANIFEST\n",
    "  --inputs INPUTS\n",
    "  --output OUTPUT\n",
);

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
const CHECK: [Opt; 4] = [
    HELP_ROW,
    optional(&["--worksheet"]),
    optional(&["--records"]),
    optional(&["--manifest"]),
];
const EVALUATE: [Opt; 6] = [
    HELP_ROW,
    optional(&["--worksheet"]),
    optional(&["--records"]),
    optional(&["--manifest"]),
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
/// the lister, the Python command and Git's listing of the tracked files there, each child under the
/// limit of the `Sources`. The caller also trusts the parent directory of `evaluate`'s `--output` path
/// and each directory above it, since [`hit_gate::write_receipt`] resolves that path by name at each
/// step. While the call runs, the caller keeps the conditions of [`check`]: the call is each child's
/// only waiter until the call reaps the child, SIGCHLD stays at its default disposition or at a handler
/// without `SA_NOCLDWAIT`, and SIGPIPE stays ignored.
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

/// `command` parses `args` before any read, then reads the inputs file for `evaluate`, the worksheet,
/// the records and the manifest under `top` or the paths `args` names, and runs the command over
/// `sources`. A command's text reaches `out` by one call of `written`, behind every read and check;
/// `evaluate` writes its text to the path of an `--output` other than an empty one or `--`, and to
/// `out` otherwise.
/// `command` returns 0 behind help or the command's text, 2 behind a usage text or the refusal line on
/// `err`, and 120 where a write or a flush of `out` or `err` fails. The checks can start Cargo, the
/// lister, the Python command and Git's listing of the tracked files, each under the limit of
/// `sources`.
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
                "sizing-worksheet check",
                CHECK_USAGE,
                CHECK_HELP,
                Prefixes::Select,
                &CHECK,
            ),
        },
        Word {
            word: "evaluate",
            reader: Reader::new(
                "sizing-worksheet evaluate",
                EVALUATE_USAGE,
                EVALUATE_HELP,
                Prefixes::Select,
                &EVALUATE,
            ),
        },
    ];
    let printed = match Commands::new(TOOL, USAGE, HELP, &words).parse(args) {
        Parsed::Help(text) => text,
        Parsed::Refused { code, text } => {
            return written(err, &text).map_or(STREAM_FAILED, |()| code);
        }
        Parsed::Run((word, values)) => match commanded(top, words[word].word, &values, sources) {
            Ok(Some(printed)) => printed,
            Ok(None) => return 0,
            Err(refusal) => return refused(err, &refusal),
        },
    };
    match written(out, &printed) {
        Ok(()) => 0,
        Err(error) => {
            let line = format!("{TOOL}: standard output: {error}\n");
            let _ = written(err, &line);
            STREAM_FAILED
        }
    }
}

/// `commanded` reads the inputs file for `evaluate`, the worksheet, the records and the manifest, and
/// discards the open items of `measurement_frame::check`. For `check` it returns the worksheet's open
/// items under `open` as JSON with a line feed. The worksheet's rules share one `Constants`. For
/// `evaluate`, `commanded` hashes the inputs and worksheet bytes that it parses and drops each buffer
/// once its digest stands.
fn commanded(
    top: &Path,
    word: &str,
    values: &Values,
    sources: &mut Sources,
) -> Result<Option<String>, Refusal> {
    let path = |name: &str, default: &str| {
        values
            .get(name)
            .map_or_else(|| top.join(default), PathBuf::from)
    };
    let inputs = match word {
        "evaluate" => {
            let what = Text::from("inputs file");
            let given = values
                .get("--inputs")
                .expect("the reader requires `--inputs` of `evaluate`");
            let raw = hit_gate::read_file(Path::new(given), Form::Text, &what, None)?;
            let document = hit_gate::parse(&raw, &what)?;
            Some((hexdigest(&raw), document))
        }
        "check" => None,
        other => unreachable!("the reader returns a word of `command`'s table, not {other}"),
    };
    let what = Text::from("sizing worksheet");
    let data = hit_gate::read_file(&path("--worksheet", WORKSHEET), Form::Text, &what, None)?;
    let worksheet = hit_gate::parse(&data, &what)?;
    let inputs = inputs.map(|(inputs_sha256, inputs)| (hexdigest(&data), inputs_sha256, inputs));
    drop(data);
    let (records, log) = measurement_frame::load(&path("--records", RECORDS_PATH))?;
    let (document, manifest_sha256) =
        hit_gate::read_document(&path("--manifest", MANIFEST), Form::Text)?;
    let qualification = match &document {
        Value::Object(members) => members.get("qualification"),
        _ => None,
    }
    .ok_or_else(|| Refusal::fault(Text::from("the manifest holds no qualification")))?;
    measurement_frame::check(sources, &records, &log, qualification, None)?;
    let mut constants = Constants::new();
    let Some((worksheet_sha256, inputs_sha256, inputs)) = inputs else {
        let open = check(&worksheet, &records, sources, &mut constants, &COUNTS)?;
        let mut printed = Object::new();
        printed.insert(
            "open",
            Value::Array(open.into_iter().map(Value::String).collect()),
        );
        return Ok(Some(hit_gate::render(&Value::Object(printed))));
    };
    let (frame, judge) = (digest("measurement_frame")?, digest("sizing_worksheet")?);
    let out = evaluate(
        &worksheet,
        &records,
        &inputs,
        &Text::from(worksheet_sha256),
        &Text::from(inputs_sha256),
        &Text::from(manifest_sha256),
        Judges {
            frame: &frame,
            worksheet: &judge,
        },
        sources,
        &mut constants,
        &COUNTS,
    )?;
    let text = hit_gate::render(&out);
    match values.get("--output") {
        Some(output) if !output.is_empty() && output != OsStr::new("--") => {
            hit_gate::write_receipt(Path::new(output), &text)?;
            Ok(None)
        }
        _ => Ok(Some(text)),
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
