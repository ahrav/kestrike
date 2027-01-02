//! One library entry serves the Quint judge's commands. [`run`] parses its arguments before any file
//! read, and every command parses the same options. A help request writes its help text and returns
//! 0, and a usage fault writes its refusal and returns 2. A refusal is one message `judge-quint:
//! <words>` ending in one line feed on standard error, and a write to standard output that returns
//! an error returns 120.
//!
//! `judge` and `pins` exit with the report's code, 0 to 3, once a report stands. On every word an error
//! of class `Refusal`, `Os` or `Key` selects exit code 2, and an error of class `Type`, `Value`,
//! `Runtime`, `Index` or `Loop` selects exit code 1. The command writes only the diagnostic and returns
//! the selected code if the write and flush succeed, or 120 if either fails. `derive`, `model-files`,
//! `blocked-cases`, `outcomes` and `properties` write one document exclusively to standard output at
//! exit 0.
//!
//! `shard`, `artifact` and `identity` with `--shard` read their run from the environment, by
//! [`shard_run`], and hold the index to the shards of that run's kind, by [`Run::shard`], ahead of
//! any other read: a listing, a name and a record of one run count its shards alike. Each
//! occurrence of `--shard` is held to the run, and the last names the shard.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::derive::{Runner, derive, pins};
use super::identity::{Paths, Shard, identity};
use super::installation::{REGISTRY, installed, trees};
use super::models::{bound_files, model_digests};
use super::readers::{read_json, write_output};
use super::registry::{Pinned, blocked_cases, declared_cases, runner_cases, shard_cases};
use super::result::RunnerView;
use super::roster::roster;
use super::run::{CI_RUN, HOST_RUN, Run, host_run_name, shard_name, shard_run};
use super::shards::shard_manifest;
use super::sources::{head, sources};
use super::view::NativeView;
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any, integer, integer_check, unrecognized};
use crate::environ::{self, Environ};
use crate::genmc::refusal::{Code, Error, Refusal, tool_failure};
use crate::json::{self, Integer, Object, Value};
use crate::python::hexdigest;
use crate::quint_check::{Case, Expected};
use crate::stream::Unbuffered;
use crate::text::Text;

const TOOL: &str = "judge-quint";
const STREAM_FAILED: u8 = 120;

const WORDS: [&str; 14] = [
    "trees",
    "installed",
    "identity",
    "judge",
    "pins",
    "shard",
    "artifact",
    "host-run",
    "derive",
    "model-files",
    "blocked-cases",
    "outcomes",
    "properties",
    "sources",
];

const HELP: &str = concat!(
    "usage: judge-quint [-h] [--shard SHARD] [--jdk JDK] [--java JAVA] [--node NODE]\n",
    "                   [--apalache APALACHE] [--quint QUINT] [--modules MODULES]\n",
    "                   [--evidence EVIDENCE] [--revision REVISION]\n",
    "                   {trees,installed,identity,judge,pins,shard,artifact,host-run,derive,model-files,blocked-cases,outcomes,properties,sources}\n\n",
    "Pin the Quint installation and judge the Quint models' cases.\n\n",
    "positional arguments:\n",
    "  {trees,installed,identity,judge,pins,shard,artifact,host-run,derive,model-files,blocked-cases,outcomes,properties,sources}\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --shard SHARD\n",
    "  --jdk JDK\n",
    "  --java JAVA\n",
    "  --node NODE\n",
    "  --apalache APALACHE\n",
    "  --quint QUINT\n",
    "  --modules MODULES\n",
    "  --evidence EVIDENCE\n",
    "  --revision REVISION\n\n",
    "shard, artifact and identity hold --shard to the run that GITHUB_RUN_ID and\n",
    "GITHUB_RUN_ATTEMPT name, or QUINT_HOST_RUN, and refuse it where no run is\n",
    "named or the run's kind has no shard of that index.\n",
);

const OPTIONS: [Opt; 11] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["command"],
        kind: Kind::Positional,
    },
    Opt {
        names: &["--shard"],
        kind: Kind::Repeated {
            check: integer_check,
        },
    },
    value(&["--jdk"]),
    value(&["--java"]),
    value(&["--node"]),
    value(&["--apalache"]),
    value(&["--quint"]),
    value(&["--modules"]),
    value(&["--evidence"]),
    value(&["--revision"]),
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

fn usage(help: &str) -> &str {
    help.split_once("\n\n").map_or(help, |(usage, _)| usage)
}

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let environ: Environ = std::env::vars_os().collect();
    run_declared(
        top,
        args,
        &environ,
        Declared::checkout(top),
        &mut Unbuffered(stdout.as_fd()),
        &mut Unbuffered(stderr.as_fd()),
    )
}

/// A judgment checks evidence against the declarations in `Declared`: `admits` selects the runner's
/// cases by name, and `registry` is the base directory of [`REGISTRY`].
#[derive(Clone, Copy)]
pub struct Declared<'a> {
    admits: &'a dyn Fn(&str) -> bool,
    registry: &'a Path,
}

fn every(_: &str) -> bool {
    true
}

impl<'a> Declared<'a> {
    pub const fn new(admits: &'a dyn Fn(&str) -> bool, registry: &'a Path) -> Self {
        Self { admits, registry }
    }

    /// `checkout` admits every runner case and uses `top` as the base directory for [`REGISTRY`].
    pub const fn checkout(top: &'a Path) -> Self {
        Self::new(&every, top)
    }

    fn picked<'c>(&self, cases: impl IntoIterator<Item = &'c Case>) -> Vec<Case> {
        cases
            .into_iter()
            .filter(|case| (self.admits)(&case.fields().name))
            .cloned()
            .collect()
    }
}

enum Done {
    Quiet,
    Printed(Vec<u8>),
    Judged {
        line: Vec<u8>,
        reason: Option<String>,
        code: u8,
    },
    Refused {
        code: u8,
        reason: String,
    },
}

/// `run_declared` executes [`run`]'s commands with caller-supplied environment, declarations, and
/// output streams.
pub fn run_declared(
    top: &Path,
    args: &[OsString],
    environ: &Environ,
    declared: Declared<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let reader = Reader::new(TOOL, usage(HELP), HELP, Prefixes::Select, &OPTIONS);
    let (values, model) = match parse(&reader, args) {
        Parsed::Run(parsed) => parsed,
        Parsed::Help(text) => return printed(out, err, text.as_bytes()),
        Parsed::Refused { code, text } => {
            return written(err, text.as_bytes()).map_or(STREAM_FAILED, |()| code);
        }
    };
    let word = values.get("command").unwrap_or_default();
    let given = |name: &str| values.get(name).unwrap_or_default();
    let done = match word.as_bytes() {
        b"host-run" => host_run(),
        b"artifact" => artifact(&values, environ),
        b"shard" => shard(top, declared, &values, environ),
        b"trees" => trees(
            declared.registry,
            Path::new(given("--node")),
            Path::new(given("--modules")),
        )
        .map(|()| Done::Quiet),
        b"installed" => installed(
            declared.registry,
            [
                ("java", Path::new(given("--jdk"))),
                ("node", Path::new(given("--node"))),
                ("apalache", Path::new(given("--apalache"))),
                ("quint", Path::new(given("--modules"))),
            ],
        )
        .map(|()| Done::Quiet),
        b"identity" => recorded(top, declared.registry, &values, environ),
        b"pins" => pinned(
            top,
            declared,
            given("--evidence"),
            values.get("--revision"),
            environ,
        ),
        b"judge" => judged(
            top,
            declared,
            given("--evidence"),
            values.get("--revision"),
            environ,
        ),
        b"derive" => derived(
            top,
            declared,
            given("--evidence"),
            values.get("--revision"),
            environ,
        ),
        b"model-files" => model_files(top, environ),
        b"blocked-cases" => blocked(declared.registry),
        b"outcomes" => outcomes(top, declared),
        b"properties" => properties(top, declared, &model),
        b"sources" => sources(top, given("--revision"), environ).map(|()| Done::Quiet),
        _ => unreachable!("parse admits the fourteen words of WORDS alone"),
    };
    match done {
        Ok(Done::Quiet) => 0,
        Ok(Done::Printed(text)) => printed(out, err, &text),
        Ok(Done::Judged { line, reason, code }) => match (printed(out, err, &line), reason) {
            (0, Some(reason)) => refused(err, code, &reason),
            (0, None) => code,
            (failed, _) => failed,
        },
        Ok(Done::Refused { code, reason }) => refused(err, code, &reason),
        Err(error @ (Error::Refusal(_) | Error::Os(_) | Error::Key(_))) => {
            refused(err, 2, &error.to_string())
        }
        Err(error) => refused(err, 1, &error.to_string()),
    }
}

fn known(word: &OsStr) -> bool {
    WORDS
        .iter()
        .any(|known| known.as_bytes() == word.as_bytes())
}

fn choice(word: &OsStr) -> String {
    let choices: Vec<String> = WORDS.iter().map(|word| Text::from(*word).repr()).collect();
    format!(
        "argument command: invalid choice: {} (choose from {})",
        Text::from_os(word).repr(),
        choices.join(", ")
    )
}

fn needs(word: &[u8]) -> &'static [&'static str] {
    match word {
        b"trees" => &["--node", "--modules"],
        b"installed" => &["--jdk", "--node", "--apalache", "--modules"],
        b"identity" => &["--java", "--node", "--apalache", "--quint", "--evidence"],
        b"judge" | b"pins" | b"derive" => &["--evidence"],
        _ => &[],
    }
}

fn parse(reader: &Reader, args: &[OsString]) -> Parsed<(crate::args::Values, String)> {
    let (values, mut extras) = match reader.parse_known(args) {
        Parsed::Run(parsed) => parsed,
        Parsed::Help(text) => return Parsed::Help(text),
        Parsed::Refused { code, text } => return Parsed::Refused { code, text },
    };
    let word = values.get("command").unwrap_or_default().to_owned();
    if !known(&word) {
        return reader.refuse(choice(&word));
    }
    let mut model = String::new();
    if word == "properties" {
        match extras.first().and_then(|name| name.to_str()) {
            Some(name) if !name.starts_with('-') => {
                model = name.to_owned();
                extras.remove(0);
            }
            _ => return reader.refuse("properties needs a model's file name".to_owned()),
        }
    }
    if !extras.is_empty() {
        return reader.refuse(unrecognized(&extras));
    }
    let shard = values.get("--shard").is_some();
    let named = Text::from_os(&word);
    if matches!(word.as_bytes(), b"shard" | b"artifact") && !shard {
        return reader.refuse(format!("{named} needs --shard"));
    }
    if shard && !matches!(word.as_bytes(), b"shard" | b"artifact" | b"identity") {
        return reader.refuse(
            "--shard selects a shard, names its artifact or records its producer identity"
                .to_owned(),
        );
    }
    if word == "sources" && values.get("--revision").is_none() {
        return reader.refuse(format!("{named} needs --revision"));
    }
    if needs(word.as_bytes())
        .iter()
        .any(|name| values.get(name).is_none_or(OsStr::is_empty))
    {
        return reader.refuse(format!("{named} needs its arguments; see the usage"));
    }
    Parsed::Run((values, model))
}

fn variable(environ: &Environ, name: &str) -> Option<Text> {
    environ::get(environ, name).map(|value| Text::from_os(value))
}

fn line_of(text: String) -> Vec<u8> {
    let mut line = text.into_bytes();
    line.push(b'\n');
    line
}

fn host_run() -> Result<Done, Error> {
    let second = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| Error::Os(io::Error::other(error)))?
        .as_secs();
    let mut random = [0u8; 4];
    io::Read::read_exact(
        &mut std::fs::File::open("/dev/urandom").map_err(Error::Os)?,
        &mut random,
    )
    .map_err(Error::Os)?;
    let name = i64::try_from(second)
        .ok()
        .and_then(|second| host_run_name(second, random))
        .ok_or_else(|| tool_failure("the clock names no year of four digits".to_owned()))?;
    Ok(Done::Printed(line_of(name)))
}

/// The run that the environment names and the shard of it that `--shard` names. The refusal of
/// the run comes ahead of that of an index which the run's kind does not have. Each occurrence
/// of `--shard` is held to the run in command-line order, so the first index that the run's kind
/// does not have is refused whatever a later occurrence names, and the last occurrence names the
/// shard.
fn shard_of(values: &crate::args::Values, environ: &Environ) -> Result<(Run, usize), Error> {
    let run = shard_run(
        variable(environ, CI_RUN[0]).as_ref(),
        variable(environ, CI_RUN[1]).as_ref(),
        variable(environ, HOST_RUN).as_ref(),
    )?;
    let none = [OsString::new()];
    let given = match values.all("--shard") {
        [] => &none[..],
        given => given,
    };
    let mut index = 0;
    for spelled in given {
        let spelled = Text::from_os(spelled.as_os_str());
        index = run.shard(&integer(&spelled).map_err(tool_failure)?)?;
    }
    Ok((run, index))
}

fn artifact(values: &crate::args::Values, environ: &Environ) -> Result<Done, Error> {
    let (run, index) = shard_of(values, environ)?;
    Ok(Done::Printed(line_of(shard_name(index, &run))))
}

fn shard(
    top: &Path,
    declared: Declared<'_>,
    values: &crate::args::Values,
    environ: &Environ,
) -> Result<Done, Error> {
    let (run, index) = shard_of(values, environ)?;
    let (registry, _) = read_json(declared.registry, Path::new(REGISTRY))?;
    let cases = declared.picked(&roster(top)?);
    let checked = declared_cases(&registry, &cases, Pinned::Checked)?;
    let names: Vec<&str> = shard_cases(&checked, &run, index as u64)?
        .into_iter()
        .map(|case| case.fields().name.as_str())
        .collect();
    Ok(Done::Printed(line_of(names.join("\n"))))
}

fn recorded(
    top: &Path,
    registry: &Path,
    values: &crate::args::Values,
    environ: &Environ,
) -> Result<Done, Error> {
    let index = match values.get("--shard") {
        Some(_) => Some(shard_of(values, environ)?.1),
        None => None,
    };
    let given = |name: &str| values.get(name).unwrap_or_default();
    let paths = Paths {
        java: given("--java"),
        node: given("--node"),
        apalache: given("--apalache"),
        quint: given("--quint"),
        evidence: given("--evidence"),
    };
    let (run_id, attempt, host) = (
        variable(environ, CI_RUN[0]),
        variable(environ, CI_RUN[1]),
        variable(environ, HOST_RUN),
    );
    let shard = index.map(|index| Shard {
        index,
        run_id: run_id.as_ref(),
        attempt: attempt.as_ref(),
        host: host.as_ref(),
    });
    let models = super::models::model_files(top, environ)
        .and_then(|files| model_digests(top, &files).digests());
    let listing = models.as_ref().map_err(super::models::rebuilt);
    identity(registry, &paths, shard.as_ref(), listing, environ).map(|()| Done::Quiet)
}

/// `revision` falls back to the commit ID named by `HEAD` at `top`. An empty result from `head`
/// yields `None`.
pub(super) fn revision(
    top: &Path,
    given: Option<&OsStr>,
    environ: &Environ,
) -> Result<Option<Text>, Error> {
    if let Some(given) = given.filter(|given| !given.is_empty()) {
        return Ok(Some(Text::from_os(given)));
    }
    let head = head(top, environ)?;
    Ok((!head.is_empty()).then(|| Text::from(head.as_str())))
}

fn directory() -> Result<PathBuf, Error> {
    std::env::current_dir().map_err(Error::Os)
}

fn loaded<T>(top: &Path, made: Result<T, Error>) -> Result<T, Error> {
    made.map_err(|error| Error::Refusal(unloaded(top, error)))
}

fn unloaded(top: &Path, error: Error) -> Refusal {
    match error {
        Error::Refusal(refusal) => refusal,
        other => Refusal::new(
            Code::ToolFailure,
            format!(
                "the runner {} gives no cases: {other}",
                top.join("quint").display()
            ),
        ),
    }
}

/// `report_of` uses `Unloaded` where `NativeView::load` fails. [`Runner::unloaded`] ends each
/// turn before the turn queries the view; the fallible methods return the stored refusal and the
/// others zero or empty values.
pub(super) struct Unloaded<'a>(pub(super) &'a Refusal);

impl Unloaded<'_> {
    fn refused<T>(&self) -> Result<T, Error> {
        Err(Error::Refusal(self.0.clone()))
    }
}

impl RunnerView for Unloaded<'_> {
    fn command(&self, _: &Case, _: &Path, _: &Path, _: Option<u16>) -> Result<Vec<Text>, Error> {
        self.refused()
    }

    fn inputs(&self, _: &Case) -> Result<Vec<(String, String)>, Error> {
        self.refused()
    }

    fn judge(&self, _: &Case, _: &str, _: &Integer) -> Result<Object, Error> {
        self.refused()
    }

    fn constants(&self, _: &Case) -> Result<Object, Error> {
        self.refused()
    }

    fn replays(&self, _: &Case) -> Result<bool, Error> {
        self.refused()
    }

    fn replay_traces(&self) -> u64 {
        0
    }

    fn replay_actions(&self) -> Result<Vec<String>, Error> {
        self.refused()
    }

    fn samples(&self) -> String {
        String::new()
    }

    fn witnesses(&self) -> Result<Vec<String>, Error> {
        self.refused()
    }
}

fn pinned(
    top: &Path,
    declared: Declared<'_>,
    evidence: &OsStr,
    given: Option<&OsStr>,
    environ: &Environ,
) -> Result<Done, Error> {
    let revision = revision(top, given, environ)?;
    let view = loaded(top, NativeView::load(top))?;
    let listed = view
        .cases()
        .map(|cases| declared.picked(cases))
        .map_err(|error| unloaded(top, error));
    let runner = match &listed {
        Ok(cases) => Runner::new(cases, view.runner_constants()),
        Err(refusal) => Runner::unlisted(refusal, view.runner_constants()),
    };
    let found = pins(
        &view,
        top,
        declared.registry,
        Path::new(evidence),
        revision.as_ref(),
        runner,
        environ,
        &directory()?,
    );
    match found {
        Ok(entries) => Ok(Done::Printed(line_of(entries))),
        Err(Error::Refusal(refusal)) => Ok(Done::Refused {
            code: refusal.code().exit(),
            reason: refusal.reason().to_owned(),
        }),
        Err(other) => Err(other),
    }
}

fn judged_by(
    view: &impl RunnerView,
    top: &Path,
    registry: &Path,
    evidence: &OsStr,
    revision: Option<&Text>,
    runner: Runner<'_>,
    environ: &Environ,
) -> Result<(Value, Value), Error> {
    derive(
        view,
        top,
        registry,
        Path::new(evidence),
        revision,
        Pinned::Checked,
        None,
        runner,
        environ,
        &directory()?,
    )
}

fn report_of(
    top: &Path,
    declared: Declared<'_>,
    evidence: &OsStr,
    revision: Option<&Text>,
    environ: &Environ,
) -> Result<(Object, Object), Error> {
    let registry = declared.registry;
    let pair = match NativeView::load(top) {
        Ok(view) => {
            let listed = view
                .cases()
                .map(|cases| declared.picked(cases))
                .map_err(|error| unloaded(top, error));
            let runner = match &listed {
                Ok(cases) => Runner::new(cases, view.runner_constants()),
                Err(refusal) => Runner::unlisted(refusal, view.runner_constants()),
            };
            judged_by(&view, top, registry, evidence, revision, runner, environ)?
        }
        Err(error) => {
            let refusal = unloaded(top, error);
            let runner = Runner::unloaded(&refusal);
            judged_by(
                &Unloaded(&refusal),
                top,
                registry,
                evidence,
                revision,
                runner,
                environ,
            )?
        }
    };
    match pair {
        (Value::Object(report), Value::Object(receipt)) => Ok((report, receipt)),
        _ => unreachable!("derive returns two objects"),
    }
}

fn indented(value: &Object) -> String {
    let mut text = json::indented_by_nonfinite(&Value::Object(value.clone()), 2);
    text.push('\n');
    text
}

fn judged(
    top: &Path,
    declared: Declared<'_>,
    evidence: &OsStr,
    given: Option<&OsStr>,
    environ: &Environ,
) -> Result<Done, Error> {
    let revision = revision(top, given, environ)?;
    let (report, mut receipt) = report_of(top, declared, evidence, revision.as_ref(), environ)?;
    let evidence = Path::new(evidence);
    if let Some(Value::Object(shards)) = report.get("shards") {
        write_output(&evidence.join("quint-shards.json"), &shard_manifest(shards))?;
        let lines: Vec<String> = match receipt.get("tool") {
            Some(Value::Object(tool)) => match tool.get("provenance") {
                Some(Value::Array(lines)) => lines
                    .iter()
                    .map(|line| crate::python::str_of(line).to_string())
                    .collect(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        write_output(
            &evidence.join("pins.txt"),
            &format!("{}\n", lines.join("\n")),
        )?;
    }
    let written = indented(&report);
    write_output(&evidence.join("report.json"), &written)?;
    if let Some(Value::Object(inputs)) = receipt.get_mut("inputs") {
        inputs.insert(
            "report.json",
            Value::String(hexdigest(written.as_bytes()).into()),
        );
    }
    write_output(&evidence.join("receipt.json"), &indented(&receipt))?;
    let reason = match report.get("reason") {
        Some(reason) if crate::python::truthy(reason) => {
            Some(crate::python::str_of(reason).to_string())
        }
        _ => None,
    };
    let code = match report.get("code") {
        Some(Value::Integer(code)) => code.to_string().parse().unwrap_or(2),
        _ => 2,
    };
    Ok(Done::Judged {
        line: line_of(json::line_sorted(&Value::Object(report))),
        reason,
        code,
    })
}

fn derived(
    top: &Path,
    declared: Declared<'_>,
    evidence: &OsStr,
    given: Option<&OsStr>,
    environ: &Environ,
) -> Result<Done, Error> {
    let revision = given.filter(|given| !given.is_empty()).map(Text::from_os);
    let (report, receipt) = report_of(top, declared, evidence, revision.as_ref(), environ)?;
    let mut pair = Object::new();
    pair.insert("receipt", Value::Object(receipt));
    pair.insert("report", Value::Object(report));
    Ok(Done::Printed(line_of(json::line_sorted(&Value::Object(
        pair,
    )))))
}

fn model_files(top: &Path, environ: &Environ) -> Result<Done, Error> {
    let mut seen = std::collections::BTreeSet::new();
    let mut lines = Vec::new();
    for path in bound_files(top, environ)? {
        if seen.insert(path.clone()) {
            let Some(path) = path.to_str().filter(|path| !path.contains('\n')) else {
                return Err(tool_failure(format!(
                    "the bound file {} is no UTF-8 path of one line",
                    Text::from_os(path.as_os_str()).repr()
                )));
            };
            lines.push(path.to_owned());
        }
    }
    Ok(Done::Printed(line_of(lines.join("\n"))))
}

fn blocked(registry: &Path) -> Result<Done, Error> {
    let (registry, digest) = read_json(registry, Path::new(REGISTRY))?;
    let mut document = Object::new();
    document.insert("blocked", Value::Object(blocked_cases(&registry)?));
    document.insert("sha256", Value::String(digest.into()));
    Ok(Done::Printed(line_of(json::line_sorted(&Value::Object(
        document,
    )))))
}

fn outcomes(top: &Path, declared: Declared<'_>) -> Result<Done, Error> {
    let mut document = Object::new();
    let cases = loaded(top, roster(top).map(|cases| declared.picked(&cases)))?;
    runner_cases(&cases)?;
    for case in &cases {
        let fields = case.fields();
        let name = fields.name.as_str();
        let property = |property: &Option<String>| {
            property
                .as_deref()
                .map_or(Value::Null, |property| Value::String(property.into()))
        };
        let mut members = Object::new();
        let expected = match fields.expected {
            Expected::Ok => "ok",
            Expected::Violation => "violation",
        };
        members.insert("expected", Value::String(expected.into()));
        members.insert("invariant", property(&fields.invariant));
        members.insert("temporal", property(&fields.temporal));
        document.insert(name, Value::Object(members));
    }
    Ok(Done::Printed(line_of(json::line_sorted(&Value::Object(
        document,
    )))))
}

fn properties(top: &Path, declared: Declared<'_>, model: &str) -> Result<Done, Error> {
    let answer = loaded(top, super::properties::read(top, declared.admits, model))?;
    Ok(Done::Printed(line_of(json::line_sorted(&answer))))
}

fn written(stream: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()
}

fn printed(out: &mut dyn Write, err: &mut dyn Write, bytes: &[u8]) -> u8 {
    match written(out, bytes) {
        Ok(()) => 0,
        Err(error) => {
            let line = format!("{TOOL}: standard output: {error}\n");
            let _ = written(err, line.as_bytes());
            STREAM_FAILED
        }
    }
}

fn refused(err: &mut dyn Write, exit: u8, words: &str) -> u8 {
    let line = format!("{TOOL}: {words}\n");
    written(err, line.as_bytes()).map_or(STREAM_FAILED, |()| exit)
}
