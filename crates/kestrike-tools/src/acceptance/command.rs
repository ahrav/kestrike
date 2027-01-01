//! One library entry serves acceptance's commands `check` and `judge`. [`command`] parses its
//! arguments before any read; builds the acceptance context over the manifest, the catalog, the
//! records, the Quint manifest and the sizing worksheet; reads and parses the acceptance record; and
//! for `judge` reads and parses the inputs file and judges it through [`ExistingJudges`]. It writes
//! each command's text once, behind every read and check, and returns 0, 1, 2 or 120.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use super::record::at;
use super::{
    Digests, ExistingJudges, IMAGE, LANE_TIMEOUT, LaneAdapter, QUINT, RECORD, check, context, judge,
};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any};
use crate::hardware_lane::profile_lane;
use crate::hit_gate::{self, Form, Lane, MANIFEST, OBLIGATIONS, Refusal};
use crate::json::{self, Object, Value};
use crate::judges;
use crate::measurement_frame::{RECORDS_PATH, Sources, checkout_sources, unresolved};
use crate::python::hexdigest;
use crate::sizing_worksheet::{COUNTS, Constants, WORKSHEET};
use crate::stream::Unbuffered;
use crate::text::{Text, text};

const TOOL: &str = "acceptance";
const STREAM_FAILED: u8 = 120;
const LANE: &Lane<'static> = &profile_lane;
const UNITS: &[&str] = &COUNTS;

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
/// the lister and Git's listing of the tracked files there, each under the limit of
/// the `Sources`, and `judge` starts the tool `verify-receipts` of this process's image, [`IMAGE`],
/// on the resolved `top` at most once for each lane whose paths and pins pass the lane's checks, under
/// [`LANE_TIMEOUT`]. The lane's pins bind the verifier's judgment since it reads the catalog and the
/// Quint manifest of the checkout at `top`, and a lane's `judge_sha256` names the verifier that ran
/// since the child runs the image whose build holds the digests. The caller also trusts the
/// acceptance record, the inputs file, each path the inputs file names, each path a campaign so
/// named names, the receipts and samples files that a hit gate campaign names,
/// the comparison receipt and the evidence files that a sizing inputs file
/// names and each directory that holds a receipt so named, which the judges read with the caller's
/// authority, and the parent directory of `judge`'s `--output` path and each directory above it, since
/// [`hit_gate::write_receipt`] resolves that path by name at each step. The caller ensures that `run`
/// is each child's only waiter until it reaps the child, that the process may signal each child it
/// starts, that SIGCHLD stays at its default disposition or at a handler without `SA_NOCLDWAIT`, and
/// that SIGPIPE stays ignored.
///
/// For each lane, as [`LaneAdapter::lane`] states, the caller keeps every other writer out of the
/// evidence tree, bounds the tree's bytes and the time a listing takes, and keeps the catalog and
/// the Quint manifest unchanged. The lane's limit of [`LANE_TIMEOUT`] counts on
/// [`std::time::Instant`] from the return of the spawn to the end of both output streams and the exit.
/// At the deadline of either limit, or after a pipe fault, `run` attempts SIGKILL to the child's PID
/// alone if `run` has yet to observe the child's exit, including when the status check returns an
/// error other than `ECHILD`.
/// Where that send fails, the child goes on unsignalled. The wait that follows either outcome has
/// no limit and can keep either `check` or `judge` running indefinitely. The comparison judge's Git
/// reads of a file at a commit can also keep `judge` running indefinitely. The caller keeps each
/// judge's result within [`json::MAX_DEPTH`] levels, and each lane's result within three levels fewer,
/// since the receipt holds a lane's result three levels below its top: `judge` and the receipt's
/// render copy, digest and write a result by recursion, once per level. If the thread has enough stack
/// space, `judge` can write a deeper result into a receipt that [`json::parse`] refuses.
///
/// `run` returns 0 behind help, the text of `check` or a receipt whose `accepted` is the boolean
/// `true`, and 1 behind any other receipt, each once its write succeeds; 2 behind a usage fault or a
/// refusal line, a refused receipt write included; and 120 when a write to a standard stream returns
/// an error. A write to a standard stream past the soft file size limit returns `EFBIG` where the
/// process catches SIGXFSZ with the handler of [`crate::stream::catch_file_size_signal`]; under
/// SIGXFSZ's default action that write ends the process. The receipt write compares the text with that
/// limit before its first byte and refuses a longer text, which `run` reports with exit 2.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let (mut out, mut err) = (Unbuffered(stdout.as_fd()), Unbuffered(stderr.as_fd()));
    match checkout_sources(top, std::env::vars_os().collect()) {
        Ok(mut sources) => {
            let root = sources.root().to_path_buf();
            command(
                &root,
                Path::new(IMAGE),
                args,
                &mut sources,
                &mut out,
                &mut err,
            )
        }
        Err(error) => refused(&mut err, &unresolved(top, &error)),
    }
}

/// `command` parses `args` before any read, then builds the acceptance context, reads the record and,
/// for `judge`, the inputs file, under `top` or the paths `args` names, and runs the command over
/// `sources`. After all reads and checks, `command` calls `written` once for text destined for `out`.
/// `judge` writes its receipt to `out` when `--output` is absent, empty or `--`, and to the named
/// path otherwise. `judge` starts `image` as the verifier at most once per lane and only when the
/// lane's paths and pins pass its checks.
///
/// `command` returns 0 for help, for `check`'s text and for a receipt whose `accepted` is the boolean
/// `true`, 1 for any other receipt, 2 for a usage error or refusal reported on `err`, and 120 if a
/// write or flush on `out` or `err` fails.
fn command(
    top: &Path,
    image: &Path,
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
    let ended = match Commands::new(TOOL, USAGE, HELP, &words).parse(args) {
        Parsed::Help(text) => Ended::Printed(text),
        Parsed::Refused { code, text } => {
            return written(err, &text).map_or(STREAM_FAILED, |()| code);
        }
        Parsed::Run((word, values)) => {
            match commanded(top, image, words[word].word, &values, sources) {
                Ok(ended) => ended,
                Err(refusal) => return refused(err, &refusal),
            }
        }
    };
    match ended {
        Ended::Printed(text) => delivered(out, err, &text, || 0),
        Ended::PrintedReceipt(text, receipt) => delivered(out, err, &text, || exit(&receipt)),
        Ended::WrittenReceipt(receipt) => exit(&receipt),
    }
}

/// `command` wraps the parser's help text in `Ended::Printed` or uses the `Ended` that `commanded`
/// returns.
enum Ended {
    /// Help or the text of `check`, for `out`.
    Printed(String),
    /// A receipt's text for `out`, with the receipt whose `accepted` gives the exit.
    PrintedReceipt(String, Value),
    /// A receipt that `commanded` has written to the named `--output`.
    WrittenReceipt(Value),
}

/// `delivered` writes `text` to `out` and returns `code()` behind a successful write, or writes the
/// failed write's line to `err` and returns 120.
fn delivered(
    out: &mut dyn Write,
    err: &mut dyn Write,
    text: &str,
    code: impl FnOnce() -> u8,
) -> u8 {
    match written(out, text) {
        Ok(()) => code(),
        Err(error) => {
            let _ = written(err, &format!("{TOOL}: standard output: {error}\n"));
            STREAM_FAILED
        }
    }
}

/// `commanded` returns the text of `check` for `out`, and for `judge` the receipt with its text or
/// behind its write to the named `--output`. `commanded` loads the context, then reads and parses the
/// record under `acceptance record`, then for `judge` reads and parses the inputs file under
/// `inputs file`; [`judge`] then checks the record and the inputs file. A refusal of an earlier step
/// stands ahead of a later one's. The record and inputs file digests come from the bytes that
/// `commanded` parses. Behind a named `--output`, `commanded` returns the receipt after
/// `write_receipt` succeeds and propagates any write refusal. If `commanded` cannot reserve memory
/// while parsing the record or the inputs file, or while it renders the `check` or receipt text, it
/// returns [`Refusal::unfit`].
fn commanded(
    top: &Path,
    image: &Path,
    word: &str,
    values: &Values,
    sources: &mut Sources,
) -> Result<Ended, Refusal> {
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
    let record = hit_gate::parse_unique(&data, &what)?;
    match word {
        "check" => {
            let (gates, unrun) = check(&record, &ctx)?;
            let mut printed = Object::new();
            printed.insert("gates", texts(gates));
            printed.insert("unrun", texts(unrun));
            for key in ["assumptions", "excluded"] {
                printed.insert(key, at(&record, key, "the acceptance record")?.clone());
            }
            let mut text = json::try_indented_in_order_by(&Value::Object(printed), 1)?;
            text.try_reserve(1).map_err(|_| Refusal::unfit())?;
            text.push('\n');
            return Ok(Ended::Printed(text));
        }
        "judge" => {}
        other => unreachable!("the reader returns a word of `command`'s table, not {other}"),
    }
    let what = Text::from("inputs file");
    let given = values
        .get("--inputs")
        .expect("the reader requires `--inputs` of `judge`");
    let raw = hit_gate::read_file(Path::new(given), Form::Text, &what, None)?;
    let inputs = hit_gate::parse_unique(&raw, &what)?;
    let (record_sha256, inputs_sha256) =
        (Text::from(hexdigest(&data)), Text::from(hexdigest(&raw)));
    drop((data, raw));
    let (digests, judge_sha256) = (digests()?, digest("acceptance")?);
    let adapter = adapter(top, image, sources);
    let mut constants = Constants::new();
    let mut judges = ExistingJudges::new(
        &ctx,
        &log,
        sources,
        LANE,
        adapter,
        digests,
        &mut constants,
        UNITS,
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
    let text = hit_gate::render(&receipt)?;
    match values.get("--output") {
        Some(output) if !output.is_empty() && output != OsStr::new("--") => {
            hit_gate::write_receipt(Path::new(output), &text)?;
            Ok(Ended::WrittenReceipt(receipt))
        }
        _ => Ok(Ended::PrintedReceipt(text, receipt)),
    }
}

fn texts(items: Vec<Text>) -> Value {
    Value::Array(items.into_iter().map(Value::String).collect())
}

fn digests() -> Result<Digests, Refusal> {
    Ok(Digests {
        packages: digest("recovery_packages")?,
        frame: digest("measurement_frame")?,
        hit_gate: digest("hit_gate")?,
        worksheet: digest("sizing_worksheet")?,
    })
}

/// `adapter` places the catalog and the Quint manifest under `top` whatever `--obligations` names;
/// [`ExistingJudges::new`] sets the digests the lane compares their bytes with.
fn adapter(top: &Path, image: &Path, sources: &Sources) -> LaneAdapter {
    LaneAdapter {
        image: image.to_path_buf(),
        catalog: top.join(OBLIGATIONS),
        quint: top.join(QUINT),
        top: top.to_path_buf(),
        limit: LANE_TIMEOUT,
        // `ExistingJudges::new` replaces both pins with the context's digests.
        pinned: [Text::from(""), Text::from("")],
        environ: sources.environ().clone(),
    }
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

/// `refused` writes the refusal line of `refusal` to `err` and returns 2, or 120 where a write or the
/// flush fails. The line of [`Refusal::unfit`] is fixed text, for which `refused` itself asks nothing
/// of the allocator. [`Refusal::line_to`] writes every other line: by one `write_all` where the
/// line's bytes find room, and in pieces, with no further request of the allocator, where they find
/// none. A stream that takes every byte takes the same bytes either way.
fn refused(err: &mut dyn Write, refusal: &Refusal) -> u8 {
    let wrote = if refusal.is_unfit() {
        written(err, "acceptance: refused: \n")
    } else {
        refusal.line_to(err, TOOL)
    };
    wrote.map_or(STREAM_FAILED, |()| 2)
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
