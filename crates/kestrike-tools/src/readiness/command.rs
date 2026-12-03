//! One library entry serves the readiness record's commands `check`, `pin` and `digest`, and reads
//! the arguments of `judge` to refuse that command. [`command`] parses its arguments before any read.
//! `check` reads and parses the record ahead of the committed context, then checks the record against
//! that context; `pin` reads the record at its resolved path, then the pinned files, and writes the
//! record where a pin changed; `digest` prints the digest a rehearsal records for one runbook. Every
//! path that a default or the context names stands under the root of the `Sources`. The entry writes
//! each command's text once, behind every read and check, and returns 0, 2 or 120.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::{
    DEFERRED, GAMEDAY_JUDGES, INPUT_LIMIT, PINS, RECORD_LIMIT, SUBJECT, check, context,
    entry_digest, pinned, pinned_files,
};
use crate::acceptance::{self, QUINT};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any};
use crate::environ::Environ;
use crate::hit_gate::{self, Form, MANIFEST, OBLIGATIONS, Refusal};
use crate::json::{self, Value};
use crate::measurement_frame::{RECORDS_PATH, Sources, checkout_sources, unresolved};
use crate::paths;
use crate::plants::files::strerror;
use crate::recovery_packages;
use crate::sizing_worksheet::WORKSHEET;
use crate::stream::Unbuffered;
use crate::text::{Text, text};
use crate::tools::gameday_judge;

const TOOL: &str = "readiness";
const STREAM_FAILED: u8 = 120;

/// The command reads the record at this path below the root when the caller omits `--record`.
pub const RECORD: &str = "verification/readiness/failover.json";

/// The acceptance judge's key among the receipt's owning judges.
pub const ACCEPTANCE: &str = "acceptance";

/// The hit gate's key among the receipt's owning judges.
pub const HIT_GATE: &str = "hit-gate";

/// The keys of the receipt's owning judges, each the name of a judge whose digest a receipt of
/// `judge` states.
#[derive(Clone, Copy, Debug)]
pub struct OwningKeys {
    /// Each pair holds a receipt key and the name of the module of [`crate::judges::NAMES`] that the
    /// key stands for, in that order.
    pub judges: [(&'static str, &'static str); 7],
    /// Each key names the file `scripts/<key>`.
    pub scripts: [&'static str; 4],
    /// The game-day judge's key.
    pub tool: &'static str,
}

/// The owning judges of a receipt of `judge`.
pub const OWNING: OwningKeys = OwningKeys {
    judges: [
        (ACCEPTANCE, "acceptance"),
        ("hardware-lane", "hardware_lane"),
        (HIT_GATE, "hit_gate"),
        ("measurement-frame", "measurement_frame"),
        ("recovery-packages", "recovery_packages"),
        ("select-tests", "selector"),
        ("sizing-worksheet", "sizing_worksheet"),
    ],
    scripts: [
        "verify-receipts.py",
        "hardware-lane.py",
        "reproduce-test.py",
        "select-tests.py",
    ],
    tool: gameday_judge::NAME,
};

const USAGE: &str = "usage: readiness [-h] {check,judge,pin,digest} ...";
const HELP: &str = concat!(
    "usage: readiness [-h] {check,judge,pin,digest} ...\n\n",
    "Check the failover readiness record, judge its evidence and write its pins.\n\n",
    "positional arguments:\n",
    "  {check,judge,pin,digest}\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
);
const CHECK_USAGE: &str = "usage: readiness check [-h] [--record RECORD]";
const CHECK_HELP: &str = concat!(
    "usage: readiness check [-h] [--record RECORD]\n\n",
    "optional arguments:\n",
    "  -h, --help       show this help message and exit\n",
    "  --record RECORD\n",
);
const PIN_USAGE: &str = "usage: readiness pin [-h] [--record RECORD]";
const PIN_HELP: &str = concat!(
    "usage: readiness pin [-h] [--record RECORD]\n\n",
    "optional arguments:\n",
    "  -h, --help       show this help message and exit\n",
    "  --record RECORD\n",
);
const JUDGE_USAGE: &str =
    "usage: readiness judge [-h] [--record RECORD] --inputs INPUTS [--output OUTPUT]";
const JUDGE_HELP: &str = concat!(
    "usage: readiness judge [-h] [--record RECORD] --inputs INPUTS [--output OUTPUT]\n\n",
    "optional arguments:\n",
    "  -h, --help       show this help message and exit\n",
    "  --record RECORD\n",
    "  --inputs INPUTS\n",
    "  --output OUTPUT\n",
);
const DIGEST_USAGE: &str = "usage: readiness digest [-h] runbook";
const DIGEST_HELP: &str = concat!(
    "usage: readiness digest [-h] runbook\n\n",
    "positional arguments:\n",
    "  runbook\n\n",
    "optional arguments:\n",
    "  -h, --help  show this help message and exit\n",
);

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
const RECORD_ROW: Opt = optional(&["--record"]);
const RECORDED: [Opt; 2] = [HELP_ROW, RECORD_ROW];
const JUDGE: [Opt; 4] = [
    HELP_ROW,
    RECORD_ROW,
    Opt {
        names: &["--inputs"],
        kind: Kind::Value {
            required: true,
            check: any,
        },
    },
    optional(&["--output"]),
];
const DIGEST: [Opt; 2] = [
    HELP_ROW,
    Opt {
        names: &["runbook"],
        kind: Kind::Positional,
    },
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
/// [`command`] for `args`, the arguments behind the program's name, with the process's standard output
/// and standard error. Where `top` does not resolve, `run` writes the refusal line to standard error
/// and returns 2 where that write succeeds.
///
/// The caller trusts the checkout at `top`: `check` and `digest` build the lister from it with Cargo
/// and start the lister, the Python command and Git's listing of the tracked files there, each child
/// under the limit of the `Sources`, counted on [`std::time::Instant`] from the spawn's return to the
/// end of both streams and the exit; `pin` runs in the calling process alone. The caller also trusts
/// the record that `--record` names and each directory on the path it resolves to, and keeps every
/// other writer off that record while `pin` runs, since `pin` reads the record and, where a pin
/// changed, replaces it at that resolved path, and [`hit_gate::write_receipt`] resolves that path by
/// name at each step. `pin` resolves the record's links by recursion, one level a link up to
/// [`paths::DEPTH`], on the calling thread's stack. While the call runs, the call is each child's only
/// waiter until the call reaps the child, SIGCHLD stays at its default disposition or at a handler
/// without `SA_NOCLDWAIT`, and SIGPIPE stays ignored.
///
/// `run` returns 120 when a write to a standard stream returns an error. A write to a standard stream
/// past the soft file size limit returns `EFBIG` where the process catches SIGXFSZ with the handler of
/// [`crate::stream::catch_file_size_signal`]; under SIGXFSZ's default action that write ends the
/// process. The record's write compares the text with that limit before its first byte and refuses a
/// longer text, which `run` reports with exit 2.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let (mut out, mut err) = (Unbuffered(stdout.as_fd()), Unbuffered(stderr.as_fd()));
    let environ = std::env::vars_os().collect();
    started(top, args, environ, &mut out, &mut err)
}

/// `started` builds the `Sources` of the checkout at `top` over `environ` and runs [`command`], or
/// writes the refusal line of a `top` that does not resolve to `err` ahead of the parse.
fn started(
    top: &Path,
    args: &[OsString],
    environ: Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    match checkout_sources(top, environ) {
        Ok(mut sources) => command(args, &mut sources, out, err),
        Err(error) => refused(err, &unresolved(top, &error)),
    }
}

/// `command` parses `args` before any read and runs the command over `sources`, whose root holds the
/// record where `--record` is absent and every file the context reads. A command's text reaches `out`
/// by one call of `written`, behind every read, check and write. `command` returns 0 behind help or the
/// command's text, 2 behind a usage text or the refusal line on `err`, and 120 where a write or a flush
/// of `out` or `err` fails.
fn command(
    args: &[OsString],
    sources: &mut Sources,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let reader = |word, usage, help, table| Reader::new(word, usage, help, Prefixes::Select, table);
    let words = [
        Word {
            word: "check",
            reader: reader("readiness check", CHECK_USAGE, CHECK_HELP, &RECORDED),
        },
        Word {
            word: "judge",
            reader: reader("readiness judge", JUDGE_USAGE, JUDGE_HELP, &JUDGE),
        },
        Word {
            word: "pin",
            reader: reader("readiness pin", PIN_USAGE, PIN_HELP, &RECORDED),
        },
        Word {
            word: "digest",
            reader: reader("readiness digest", DIGEST_USAGE, DIGEST_HELP, &DIGEST),
        },
    ];
    let printed = match Commands::new(TOOL, USAGE, HELP, &words).parse(args) {
        Parsed::Help(text) => text,
        Parsed::Refused { code, text } => {
            return written(err, &text).map_or(STREAM_FAILED, |()| code);
        }
        Parsed::Run((word, values)) => match commanded(words[word].word, &values, sources) {
            Ok(printed) => printed,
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

/// `commanded` returns the output text for `word`, and a refusal for `judge` once its arguments
/// parse.
fn commanded(word: &str, values: &Values, sources: &mut Sources) -> Result<String, Refusal> {
    let root = sources.root().to_path_buf();
    let record = || {
        values
            .get("--record")
            .map_or_else(|| root.join(RECORD), PathBuf::from)
    };
    match word {
        "check" => checked(&record(), &root, sources),
        "pin" => pin(&record(), &root),
        "digest" => {
            let runbook = values
                .get("runbook")
                .expect("the reader requires the runbook of `digest`");
            let digest = entry_digest(&Text::from_os(runbook), &root, sources)?;
            Ok(format!("{digest}\n"))
        }
        "judge" => Err(Refusal::refused(Text::from(
            "the command judge is not available",
        ))),
        other => unreachable!("the reader returns a word of `command`'s table, not {other}"),
    }
}

/// `checked` reads and parses the record at `given` ahead of the committed context's reads, then
/// returns the report of [`check`] in document order at an indent of one, a line feed, the report's
/// `verdict` and a line feed.
fn checked(given: &Path, root: &Path, sources: &mut Sources) -> Result<String, Refusal> {
    let subject = Text::from(SUBJECT);
    let data = hit_gate::read_file(given, Form::Text, &subject, Some(RECORD_LIMIT))?;
    let record = recovery_packages::parse(&data, &subject)?;
    drop(data);
    let committed = context(
        root,
        || pinned_files(root, &PINS, INPUT_LIMIT),
        || {
            acceptance::context(
                sources,
                &root.join(MANIFEST),
                &root.join(OBLIGATIONS),
                &root.join(RECORDS_PATH),
                &root.join(QUINT),
                &root.join(WORKSHEET),
            )
        },
        || {
            let what = Text::from("Quint manifest");
            hit_gate::read_file(&root.join(QUINT), Form::Path, &what, None)
        },
        acceptance::check,
        hit_gate::check,
    )?;
    let report = check(&record, &committed, sources, &DEFERRED, &GAMEDAY_JUDGES)?;
    let verdict = match report.get("verdict") {
        Some(Value::String(verdict)) => verdict.to_string(),
        _ => return Err(Refusal::fault(text!("the report holds no text verdict"))),
    };
    let mut text = json::indented_in_order_by(&Value::Object(report), 1);
    for piece in ["\n", &verdict, "\n"] {
        text.push_str(piece);
    }
    Ok(text)
}

/// `pin` reads the record at the path that `given` resolves to, then the pinned files under `root`,
/// writes the record at that path where a pin changed, and returns one line for each changed pin in
/// the order that [`pinned`] returns them. If `given` contains a NUL byte, `pin` refuses the path
/// before the resolve, since [`paths::realpath`] walks such a component as a name.
fn pin(given: &Path, root: &Path) -> Result<String, Refusal> {
    let unresolved = |reason: &str| {
        Refusal::refused(text!(
            SUBJECT,
            " ",
            Text::from_os(given.as_os_str()).repr(),
            " does not resolve: ",
            crate::text::escaped(reason)
        ))
    };
    if given.as_os_str().as_bytes().contains(&0) {
        return Err(unresolved("embedded null byte"));
    }
    let path = paths::realpath(given).map_err(|error| unresolved(&strerror(&error)))?;
    let data = hit_gate::read_file(&path, Form::Text, &Text::from(SUBJECT), Some(RECORD_LIMIT))?;
    let (text, changed) = pinned(&data, &pinned_files(root, &PINS, INPUT_LIMIT)?)?;
    if !changed.is_empty() {
        hit_gate::write_receipt(&path, &text)?;
    }
    let mut lines = String::new();
    for (key, digest) in changed {
        let (_, file, _) = PINS
            .iter()
            .find(|(name, ..)| *name == key)
            .expect("each changed pin is a key of PINS");
        lines.push_str(&format!("wrote pin {key}: {digest} of {file}\n"));
    }
    Ok(lines)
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
