//! One library entry serves the measurement frame's commands `check`, `floors`, `report` and `ticket`.
//! [`command`] parses its arguments before any read, reads the manifest, the catalog and the records in
//! that order, then the command's own inputs, and writes each command's text once, behind every read
//! and check; it returns 0, 1, 2 or 120.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};

use super::check::check;
use super::floors::floor_kind;
use super::level::level;
use super::patterns::COMMIT;
use super::records::{RecordKind, Records, load};
use super::report::report;
use super::repository::{Sources, prior_log};
use super::ticket::ticket;
use super::vocabulary::{PASS, RECORDS_PATH};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any};
use crate::environ::Environ;
use crate::hardware_lane::judge_profile;
use crate::hit_gate::{self, Form, Lane, MANIFEST, OBLIGATIONS, ObligationIds, QUANTILES, Refusal};
use crate::json::{self, Integer, Object, Value};
use crate::judges;
use crate::paths;
use crate::python;
use crate::text::{self, Text, text};

const TOOL: &str = "measurement-frame";
const STREAM_FAILED: u8 = 120;

const USAGE: &str = "usage: measurement-frame [-h] {check,floors,report,ticket} ...";
const HELP: &str = concat!(
    "usage: measurement-frame [-h] {check,floors,report,ticket} ...\n\n",
    "Check the measurement frame and report a campaign against it.\n\n",
    "positional arguments:\n",
    "  {check,floors,report,ticket}\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
);
const CHECK_USAGE: &str = concat!(
    "usage: measurement-frame check [-h] [--records RECORDS] [--manifest MANIFEST] ",
    "[--obligations OBLIGATIONS] [--base BASE]",
);
const CHECK_HELP: &str = concat!(
    "usage: measurement-frame check [-h] [--records RECORDS] [--manifest MANIFEST] ",
    "[--obligations OBLIGATIONS] [--base BASE]\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --records RECORDS\n",
    "  --manifest MANIFEST\n",
    "  --obligations OBLIGATIONS\n",
    "  --base BASE\n",
);
const FLOORS_USAGE: &str = concat!(
    "usage: measurement-frame floors [-h] [--records RECORDS] [--manifest MANIFEST] ",
    "[--obligations OBLIGATIONS] --requests REQUESTS",
);
const FLOORS_HELP: &str = concat!(
    "usage: measurement-frame floors [-h] [--records RECORDS] [--manifest MANIFEST] ",
    "[--obligations OBLIGATIONS] --requests REQUESTS\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --records RECORDS\n",
    "  --manifest MANIFEST\n",
    "  --obligations OBLIGATIONS\n",
    "  --requests REQUESTS\n",
);
const REPORT_USAGE: &str = concat!(
    "usage: measurement-frame report [-h] [--records RECORDS] [--manifest MANIFEST] ",
    "[--obligations OBLIGATIONS] --campaign CAMPAIGN [--output OUTPUT]",
);
const REPORT_HELP: &str = concat!(
    "usage: measurement-frame report [-h] [--records RECORDS] [--manifest MANIFEST] ",
    "[--obligations OBLIGATIONS] --campaign CAMPAIGN [--output OUTPUT]\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --records RECORDS\n",
    "  --manifest MANIFEST\n",
    "  --obligations OBLIGATIONS\n",
    "  --campaign CAMPAIGN\n",
    "  --output OUTPUT\n",
);
const TICKET_USAGE: &str = concat!(
    "usage: measurement-frame ticket [-h] [--records RECORDS] [--manifest MANIFEST] ",
    "[--obligations OBLIGATIONS] --campaign CAMPAIGN --receipt RECEIPT --gate-head GATE_HEAD",
);
const TICKET_HELP: &str = concat!(
    "usage: measurement-frame ticket [-h] [--records RECORDS] [--manifest MANIFEST] ",
    "[--obligations OBLIGATIONS] --campaign CAMPAIGN --receipt RECEIPT --gate-head GATE_HEAD\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --records RECORDS\n",
    "  --manifest MANIFEST\n",
    "  --obligations OBLIGATIONS\n",
    "  --campaign CAMPAIGN\n",
    "  --receipt RECEIPT\n",
    "  --gate-head GATE_HEAD\n",
);

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
const CHECK: [Opt; 5] = [
    HELP_ROW,
    optional(&["--records"]),
    optional(&["--manifest"]),
    optional(&["--obligations"]),
    optional(&["--base"]),
];
const FLOORS: [Opt; 5] = [
    HELP_ROW,
    optional(&["--records"]),
    optional(&["--manifest"]),
    optional(&["--obligations"]),
    Opt {
        names: &["--requests"],
        kind: Kind::Value {
            required: true,
            check: count_check,
        },
    },
];
const REPORT: [Opt; 6] = [
    HELP_ROW,
    optional(&["--records"]),
    optional(&["--manifest"]),
    optional(&["--obligations"]),
    required(&["--campaign"]),
    optional(&["--output"]),
];
const TICKET: [Opt; 7] = [
    HELP_ROW,
    optional(&["--records"]),
    optional(&["--manifest"]),
    optional(&["--obligations"]),
    required(&["--campaign"]),
    required(&["--receipt"]),
    required(&["--gate-head"]),
];

const fn required(names: &'static [&'static str]) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required: true,
            check: any,
        },
    }
}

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
/// [`command`] for `args`, the arguments behind the program's name, on the resolved top, with
/// [`report`] as the reporter and the process's standard output and standard error. Where `top` does
/// not resolve, `run` writes the refusal line to standard error and returns 2, or 120 where that write
/// fails.
///
/// The caller trusts the checkout at `top`: the checks build the lister from it with Cargo and start
/// the lister, the Python command and Git's listing of the tracked files there, each child under the
/// limit of the `Sources`, and [`report`] starts Git there for each record it reads at a campaign's
/// commit, with no time limit. The caller also trusts the parent directory of `report`'s `--output`
/// path and each directory above it, since [`hit_gate::write_receipt`] resolves that path by name at
/// each step. While the call runs, the caller keeps the conditions of [`report`]: the call is each
/// child's only waiter until the call reaps the child, SIGCHLD stays at its default disposition or at a
/// handler without `SA_NOCLDWAIT`, and SIGPIPE stays ignored. [`report`] waits with no bound to reap a
/// child killed at its limit, so the call of `report` or `ticket` has no bound on its runtime.
///
/// `run` returns 120 for a write that returns an error. A write past the soft file size limit returns
/// `EFBIG` where the process catches SIGXFSZ with the handler of
/// [`crate::stream::catch_file_size_signal`]; under SIGXFSZ's default action that write ends the
/// process.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let (mut out, mut err) = (Standard(stdout.as_fd()), Standard(stderr.as_fd()));
    match checkout_sources(top, std::env::vars_os().collect()) {
        Ok(mut sources) => {
            let root = sources.root().to_path_buf();
            command(&root, args, &mut sources, &mut report, &mut out, &mut err)
        }
        Err(error) => refused(&mut err, &unresolved(top, &error)),
    }
}

/// `Reporter` has the signature of [`report`], which derives the receipt of `report` and `ticket`.
type Reporter<'r> = dyn FnMut(
        &mut Sources,
        &Records,
        &Value,
        &Value,
        &Text,
        &Value,
        &Text,
        &ObligationIds,
        &Lane<'_>,
        &Text,
    ) -> Result<Value, Refusal>
    + 'r;

/// `unresolved` is the refusal of a `top` that does not resolve. It escapes each unprintable character
/// of `error`'s text, so the refusal is one line.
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

/// `checkout_sources` returns the `Sources` whose root and build directory are `top` resolved by
/// [`paths::resolve`], with the first variable of each name of `environ` in order and the defaults of
/// [`Sources::new`]: `cargo`, `python3`, the 600-second limit and the blob limit. Each Cargo, lister
/// and Python child of a check runs under that limit, and so does the `git ls-files` child of
/// [`tracked`](super::tracked), which takes the limit of its `Sources`. The Git children of
/// [`prior_log`] and [`git_show`](super::git_show) run with no bound.
///
/// # Errors
///
/// `checkout_sources` returns the error of [`paths::resolve`] where `top` does not resolve.
pub fn checkout_sources(top: &Path, environ: Environ) -> io::Result<Sources> {
    let root = paths::resolve(top)?;
    Ok(Sources::new(root.clone(), root, environ))
}

/// `command` parses `args` before any read, then reads the manifest, the catalog and the records under
/// `top` or the paths `args` names, and runs the command over `sources`, with `reporter` deriving the
/// receipt of `report` and `ticket`. The command's text reaches `out` by one call of `written`, behind
/// every read and check; `report` writes its receipt to the path of an `--output` other than an empty
/// one or `--` and writes nothing to `out`. `command` returns 0 behind help, the text of `check` or
/// `floors` or a `PASS` ticket, 1 behind the receipt of `report` or another ticket, 2 behind a usage
/// text or the refusal line on `err`, and 120 where a write fails.
fn command(
    top: &Path,
    args: &[OsString],
    sources: &mut Sources,
    reporter: &mut Reporter<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let words = [
        Word {
            word: "check",
            reader: Reader::new(
                "measurement-frame check",
                CHECK_USAGE,
                CHECK_HELP,
                Prefixes::Select,
                &CHECK,
            ),
        },
        Word {
            word: "floors",
            reader: Reader::new(
                "measurement-frame floors",
                FLOORS_USAGE,
                FLOORS_HELP,
                Prefixes::Select,
                &FLOORS,
            ),
        },
        Word {
            word: "report",
            reader: Reader::new(
                "measurement-frame report",
                REPORT_USAGE,
                REPORT_HELP,
                Prefixes::Select,
                &REPORT,
            ),
        },
        Word {
            word: "ticket",
            reader: Reader::new(
                "measurement-frame ticket",
                TICKET_USAGE,
                TICKET_HELP,
                Prefixes::Select,
                &TICKET,
            ),
        },
    ];
    let (printed, exit) = match Commands::new(TOOL, USAGE, HELP, &words).parse(args) {
        Parsed::Help(text) => (text, 0),
        Parsed::Refused { code, text } => {
            return written(err, &text).map_or(STREAM_FAILED, |()| code);
        }
        Parsed::Run((word, values)) => {
            match commanded(top, words[word].word, &values, sources, reporter) {
                Ok(done) => done,
                Err(refusal) => return refused(err, &refusal),
            }
        }
    };
    if printed.is_empty() {
        return exit;
    }
    match written(out, &printed) {
        Ok(()) => exit,
        Err(error) => {
            let line = format!("{TOOL}: standard output: {error}\n");
            let _ = written(err, &line);
            STREAM_FAILED
        }
    }
}

/// `commanded` reads the manifest, the catalog and the records, with the hit gate's check of the
/// manifest ahead of the records, and returns the text for `out` and the exit of the command `word`.
fn commanded(
    top: &Path,
    word: &str,
    values: &Values,
    sources: &mut Sources,
    reporter: &mut Reporter<'_>,
) -> Result<(String, u8), Refusal> {
    let path = |name: &str, default: &str| {
        values
            .get(name)
            .map_or_else(|| top.join(default), PathBuf::from)
    };
    let (document, manifest_sha256) =
        hit_gate::read_document(&path("--manifest", MANIFEST), Form::Text)?;
    let ids = hit_gate::obligation_ids(&path("--obligations", OBLIGATIONS), Form::Text)?;
    hit_gate::check(&document, &ids)?;
    let (records, log) = load(&path("--records", RECORDS_PATH))?;
    let qualification = || {
        match &document {
            Value::Object(members) => members.get("qualification"),
            _ => None,
        }
        .ok_or_else(|| Refusal::fault(Text::from("the manifest holds no qualification")))
    };
    let shared = || Shared {
        records: &records,
        log: &log,
        document: &document,
        manifest_sha256: Text::from(manifest_sha256.as_str()),
        ids: &ids,
    };
    match word {
        "check" => Ok((
            checked(values, sources, &records, &log, qualification()?)?,
            0,
        )),
        "floors" => Ok((
            floors(values, sources, &records, &log, qualification()?)?,
            0,
        )),
        "report" => reported(values, sources, reporter, &shared()),
        "ticket" => ticketed(values, sources, reporter, &shared()),
        other => unreachable!("the reader returns a word of `command`'s table, not {other}"),
    }
}

/// `Shared` holds the reads of `commanded` that `report` and `ticket` pass to the reporter.
struct Shared<'r> {
    records: &'r Records,
    log: &'r Value,
    document: &'r Value,
    manifest_sha256: Text,
    ids: &'r ObligationIds,
}

/// `reported` derives the campaign's receipt and returns its text with exit 1, or an empty text once
/// it writes the receipt to a nonempty `--output` other than `--`.
fn reported(
    values: &Values,
    sources: &mut Sources,
    reporter: &mut Reporter<'_>,
    shared: &Shared<'_>,
) -> Result<(String, u8), Refusal> {
    let (_, out) = derived(values, sources, reporter, shared)?;
    match values
        .get("--output")
        .filter(|output| !output.is_empty() && *output != "--")
    {
        Some(output) => {
            hit_gate::write_receipt(Path::new(output), &out)?;
            Ok((String::new(), 1))
        }
        None => Ok((out, 1)),
    }
}

/// `ticketed` refuses a gate head that `COMMIT` does not match whole, then reads the receipt file,
/// both ahead of the campaign file. It refuses receipt bytes that differ from the text of the
/// receipt the campaign derives, and returns the ticket block of the derived receipt with exit 0 for
/// a `PASS` verdict and 1 for another. The comparison and the block's digest read the one buffer of
/// the receipt file's one read.
fn ticketed(
    values: &Values,
    sources: &mut Sources,
    reporter: &mut Reporter<'_>,
    shared: &Shared<'_>,
) -> Result<(String, u8), Refusal> {
    let given = |name: &str| values.get(name).unwrap_or_default();
    let head = Text::from_os(given("--gate-head"));
    if !COMMIT.fullmatch(&head) {
        return Err(Refusal::refused(text!(
            "gate head ",
            head.repr(),
            " is no 40-hex commit"
        )));
    }
    let path = Path::new(given("--receipt"));
    let bytes = hit_gate::read_file(path, Form::Text, &Text::from("receipt"), None)?;
    let (receipt, out) = derived(values, sources, reporter, shared)?;
    if bytes != out.as_bytes() {
        return Err(Refusal::refused(text!(
            "receipt ",
            path,
            " is not the bytes campaign ",
            Path::new(given("--campaign")),
            " derives under this script, the hit gate, the committed records, the manifest and the \
             evidence files"
        )));
    }
    let block = ticket(&receipt, &Text::from(python::hexdigest(&bytes)), &head)?;
    Ok((block.to_string(), verdict_exit(&receipt)))
}

/// `derived` reads the campaign file once, parses it and digests those bytes, and has `reporter`
/// derive the campaign's receipt under the frame's build-time digest. It returns the receipt and its
/// rendered text.
fn derived(
    values: &Values,
    sources: &mut Sources,
    reporter: &mut Reporter<'_>,
    shared: &Shared<'_>,
) -> Result<(Value, String), Refusal> {
    let path = Path::new(values.get("--campaign").unwrap_or_default());
    let data = hit_gate::read_file(path, Form::Text, &Text::from("campaign"), None)?;
    let campaign = hit_gate::parse(&data, &text!("campaign ", path))?;
    let campaign_sha256 = Text::from(python::hexdigest(&data));
    drop(data);
    let judge_sha256 = judges::digest("measurement_frame").ok_or_else(|| {
        Refusal::fault(Text::from(
            "the build holds no digest of the judge measurement_frame",
        ))
    })?;
    let receipt = reporter(
        sources,
        shared.records,
        shared.log,
        &campaign,
        &campaign_sha256,
        shared.document,
        &shared.manifest_sha256,
        shared.ids,
        &lane,
        &Text::from(judge_sha256),
    )?;
    drop(campaign);
    let out = hit_gate::render(&receipt);
    Ok((receipt, out))
}

/// `verdict_exit` is 0 where the receipt's `comparison.ticket.verdict` is [`PASS`], and 1 otherwise.
fn verdict_exit(receipt: &Value) -> u8 {
    let verdict = ["comparison", "ticket", "verdict"]
        .iter()
        .try_fold(receipt, |value, key| match value {
            Value::Object(members) => members.get(key),
            _ => None,
        });
    u8::from(verdict != Some(&Value::String(Text::from(PASS))))
}

/// `lane` judges a profile's receipts with [`judge_profile`] under the revision the gate names.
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

fn checked(
    values: &Values,
    sources: &mut Sources,
    records: &Records,
    log: &Value,
    qualification: &Value,
) -> Result<String, Refusal> {
    let base = values.get("--base").map(Text::from_os);
    if base.as_ref().is_some_and(Text::is_empty) {
        return Err(Refusal::refused(Text::from("--base names no revision")));
    }
    let prior = match &base {
        Some(base) => prior_log(sources, base)?,
        None => None,
    };
    let open = check(sources, records, log, qualification, prior.as_ref())?;
    let mut printed = Object::new();
    printed.insert(
        "open",
        Value::Array(open.into_iter().map(Value::String).collect()),
    );
    Ok(format!(
        "{}\n",
        json::indented_by_nonfinite(&Value::Object(printed), 1)
    ))
}

fn floors(
    values: &Values,
    sources: &mut Sources,
    records: &Records,
    log: &Value,
    qualification: &Value,
) -> Result<String, Refusal> {
    let given = Text::from_os(values.get("--requests").unwrap_or_default());
    let requests = count(&given).map_err(|error| Refusal::fault(Text::from(error)))?;
    if requests < Integer::from(0_u64) {
        return Err(Refusal::refused(Text::from("--requests is negative")));
    }
    let requests: u64 = requests.to_string().parse().map_err(|_| {
        Refusal::refused(text!(
            "--requests ",
            requests,
            " is above 18446744073709551615, the largest count a floor takes"
        ))
    })?;
    check(sources, records, log, qualification, None)?;
    let (m, tail, z) = level(
        records.get(RecordKind::Statistics).document(),
        records.get(RecordKind::Policy).document(),
    )?;
    let mut kinds = Object::new();
    for (name, quantile) in QUANTILES {
        kinds.insert(
            name,
            Value::String(Text::from(floor_kind(requests, quantile))),
        );
    }
    let mut printed = Object::new();
    printed.insert("requests", Value::Integer(Integer::from(requests)));
    printed.insert("kinds", Value::Object(kinds));
    printed.insert("m", Value::Integer(Integer::from(m)));
    printed.insert("per_tail", Value::Float(tail));
    printed.insert("z", Value::Float(z));
    Ok(format!("{}\n", json::line(&Value::Object(printed))))
}

/// `count` reads `text` as Python 3.9's `int` reads a text under its default limit of 4,300 digits,
/// leading zeros counted, each non-ASCII decimal digit as its ASCII digit.
fn count(text: &Text) -> Result<Integer, String> {
    let digits = text.to_str().map_or_else(
        || text.clone(),
        |spelled| Text::from(python::ascii_digits(spelled)),
    );
    python::int(&Value::String(digits)).map_err(|_| format!("invalid int value: {}", text.repr()))
}

fn count_check(text: &Text) -> Result<(), String> {
    count(text).map(drop)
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
