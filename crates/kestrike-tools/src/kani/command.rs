//! For every Kani judge command, [`run`] parses the arguments before any file read; a help request
//! writes the help and returns 0, and a usage fault writes its refusal and returns 2. A command
//! writes its output once, after its reads and checks. A refusal, a missing member and an
//! operating-system error write `judge-kani: <words>` on standard error and return 2, and malformed
//! evidence makes `run` return 2 and write `judge-kani: malformed evidence: <error>`. `judge` returns
//! the judgment's code. A failed write to standard output returns 120.
//!
//! The receipt verifier reads the output of `profiles`, `cases`, `evidence-files`, `committed` and
//! `derive`: a JSON object of string lists, LF-terminated lines, a JSON array of paths below the
//! checkout's top, and one JSON object with the members `report` and `receipt`.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::compare::compare;
use super::counts::counts;
use super::declaration::{
    band_sources, batches, declaration, declaration_with_unlisted, evidence_files, profile_cases,
};
use super::evidence::Evidence;
use super::identity::{Host, identity};
use super::judge::{committed, derive, malformed};
use super::run::{Action, Clock, HostClock, Record, git_revision, record_run};
use super::surface::check_inventory;
use super::{ACTIONS, EXPECTED};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, any, unrecognized};
use crate::genmc::refusal::{Error, lookup, read_json, tool_failure};
use crate::hit_gate::write_receipt;
use crate::json::{self, Object, Value};
use crate::python::hexdigest;
use crate::stream::Unbuffered;
use crate::text::Text;

const TOOL: &str = "judge-kani";
const STREAM_FAILED: u8 = 120;

#[derive(Clone, Copy)]
enum Command {
    Cases,
    Batches,
    Arguments,
    Identity,
    Inventory,
    Judge,
    Record,
    Compare,
    Bands,
    Profiles,
    EvidenceFiles,
    Committed,
    Derive,
    Counts,
}

/// The command words in the order the help and the invalid-choice refusal list them.
const COMMANDS: [(&str, Command); 14] = [
    ("cases", Command::Cases),
    ("batches", Command::Batches),
    ("arguments", Command::Arguments),
    ("identity", Command::Identity),
    ("inventory", Command::Inventory),
    ("judge", Command::Judge),
    ("record", Command::Record),
    ("compare", Command::Compare),
    ("bands", Command::Bands),
    ("profiles", Command::Profiles),
    ("evidence-files", Command::EvidenceFiles),
    ("committed", Command::Committed),
    ("derive", Command::Derive),
    ("counts", Command::Counts),
];

const HELP: &str = concat!(
    "usage: judge-kani [-h] [--profile PROFILE] [--kani-home KANI_HOME]\n",
    "                  [--cargo-kani CARGO_KANI] [--evidence EVIDENCE]\n",
    "                  [--revision REVISION] [--workers WORKERS] [--cap CAP]\n",
    "                  [--total TOTAL] [--index INDEX] [--start START]\n",
    "                  {cases,batches,arguments,identity,inventory,judge,record,compare,bands,profiles,evidence-files,committed,derive,counts}\n",
    "                  [{begin,remaining,batch,timeout,complete}]\n\n",
    "Check the Kani installation and judge its harness runs.\n\n",
    "positional arguments:\n",
    "  {cases,batches,arguments,identity,inventory,judge,record,compare,bands,profiles,evidence-files,committed,derive,counts}\n",
    "  {begin,remaining,batch,timeout,complete}\n",
    "                        the record action; only record takes one\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --profile PROFILE\n",
    "  --kani-home KANI_HOME\n",
    "  --cargo-kani CARGO_KANI\n",
    "  --evidence EVIDENCE\n",
    "  --revision REVISION\n",
    "  --workers WORKERS\n",
    "  --cap CAP\n",
    "  --total TOTAL\n",
    "  --index INDEX\n",
    "  --start START\n",
);

const OPTIONS: [Opt; 12] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["command"],
        kind: Kind::Positional,
    },
    value(&["--profile"]),
    value(&["--kani-home"]),
    value(&["--cargo-kani"]),
    value(&["--evidence"]),
    value(&["--revision"]),
    value(&["--workers"]),
    value(&["--cap"]),
    value(&["--total"]),
    value(&["--index"]),
    value(&["--start"]),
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

/// `run` parses `args`, the arguments behind the program's name, and runs the command with the
/// host's clocks, standard output and standard error under the checkout `top`.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    command(
        top,
        args,
        &HostClock,
        &mut Unbuffered(stdout.as_fd()),
        &mut Unbuffered(stderr.as_fd()),
    )
}

/// `command` runs one command as [`run`] does, with `clock` for the run record's times and `out` and
/// `err` for the two streams.
pub(crate) fn command(
    top: &Path,
    args: &[OsString],
    clock: &dyn Clock,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let reader = Reader::new(TOOL, usage(HELP), HELP, Prefixes::Select, &OPTIONS);
    let values = match reader.parse_known(args) {
        Parsed::Run((values, _)) => values,
        Parsed::Help(text) => return printed(out, err, text.as_bytes()),
        Parsed::Refused { code, text } => return refusal(err, code, &text),
    };
    let spelled = |name: &str| {
        values
            .get(name)
            .map(|value| value.to_string_lossy().into_owned())
    };
    let word = spelled("command").unwrap_or_default();
    let Some(&(_, chosen)) = COMMANDS.iter().find(|(name, _)| *name == word) else {
        let names: Vec<&str> = COMMANDS.iter().map(|(name, _)| *name).collect();
        return refused_usage(&reader, err, choice("command", &word, &names));
    };
    let (action, rest) = split_action(&reader, args);
    let action = match action {
        Some(one) => {
            let one = one.to_string_lossy().into_owned();
            if !ACTIONS.contains(&one.as_str()) {
                return refused_usage(&reader, err, choice("action", &one, &ACTIONS));
            }
            Some(one)
        }
        None => None,
    };
    if !rest.is_empty() {
        return refused_usage(&reader, err, unrecognized(&rest));
    }
    if let Some(action) = &action
        && !matches!(chosen, Command::Record)
    {
        let words = format!("{word} takes no action; {action} is an action of record");
        return refused_usage(&reader, err, words);
    }
    let given = |name: &str| spelled(name).filter(|value| !value.is_empty());
    let path = |name: &str| {
        values
            .get(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let profile = spelled("--profile");
    let needs = |words: &str| Err(Fault::Usage(words.to_owned()));
    let evidence =
        || path("--evidence").ok_or_else(|| Fault::Usage(format!("{word} needs --evidence")));
    let done: Result<Done, Fault> = (|| match chosen {
        Command::Cases => lines(profile_cases(&declaration(top)?, profile.as_deref())?),
        Command::Batches => {
            let cut = batches(&declaration(top)?, profile.as_deref())?;
            lines(cut.iter().map(|batch| batch.join(" ")).collect())
        }
        Command::Arguments => lines(declaration_with_unlisted(top)?.cbmc),
        Command::Bands => bands(top),
        Command::Profiles => profiles(top),
        Command::Committed => committed_document(top, &evidence()?),
        Command::EvidenceFiles => lines(evidence_files(&declaration(top)?, profile.as_deref())?),
        Command::Derive => {
            let (Some(evidence), Some(revision), Some(profile)) =
                (path("--evidence"), given("--revision"), given("--profile"))
            else {
                return needs("derive needs --evidence, --revision and --profile");
            };
            derive_document(top, &evidence, &revision, &profile)
        }
        Command::Counts => {
            let counted = counts(top, &evidence()?)?;
            let (left, declared) = counted.left;
            let note = (left > 0).then(|| {
                format!("{left} of the {declared} declared harnesses did not run here and are not printed")
            });
            Ok(Done::Judged(counted.member.into_bytes(), 0, note))
        }
        Command::Compare => {
            let (text, code) = compare(top, &evidence()?)?;
            Ok(Done::Exit(text.into_bytes(), code))
        }
        Command::Identity => {
            let evidence = evidence()?;
            let (Some(home), Some(cargo)) = (path("--kani-home"), path("--cargo-kani")) else {
                return needs("identity needs --kani-home and --cargo-kani");
            };
            let line = identity(top, &home, &cargo, &evidence)?;
            Ok(Done::Exit(line, 0))
        }
        Command::Inventory => {
            let evidence = evidence()?;
            let expected = declaration(top)?;
            check_inventory(&expected, &Evidence::new(&evidence).json("kani-list.json")?)?;
            Ok(Done::Exit(Vec::new(), 0))
        }
        Command::Record => record(top, &evidence()?, action.as_deref(), &spelled, clock),
        Command::Judge => {
            let evidence = evidence()?;
            let (Some(profile), Some(home), Some(cargo)) = (
                given("--profile"),
                path("--kani-home"),
                path("--cargo-kani"),
            ) else {
                return needs("judge needs --profile, --kani-home and --cargo-kani");
            };
            let revision = match given("--revision") {
                Some(revision) => Some(revision),
                None => git_revision(top)?,
            };
            let host = Host::Lane {
                kani_home: &home,
                cargo_kani: &cargo,
            };
            judged(top, &evidence, revision.as_deref(), &profile, &host)
        }
    })();
    match done {
        Ok(Done::Exit(bytes, code)) => match printed(out, err, &bytes) {
            0 => code,
            failed => failed,
        },
        Ok(Done::Judged(bytes, code, reason)) => match printed(out, err, &bytes) {
            0 => match reason {
                Some(reason) => refused(err, code, &reason),
                None => code,
            },
            failed => failed,
        },
        Err(Fault::Usage(words)) => refused_usage(&reader, err, words),
        Err(Fault::Failed(error)) => refused(err, 2, &fault_words(&error)),
    }
}

enum Done {
    Exit(Vec<u8>, u8),
    /// A report, its code and the words that standard error takes: the reason of a refused judgment, or what
    /// a report of `counts` leaves out.
    Judged(Vec<u8>, u8, Option<String>),
}

enum Fault {
    Usage(String),
    Failed(Error),
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

fn lines(items: Vec<String>) -> Result<Done, Fault> {
    Ok(Done::Exit(
        format!("{}\n", items.join("\n")).into_bytes(),
        0,
    ))
}

fn strings(items: &[String]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| Value::String(Text::from(item.as_str())))
            .collect(),
    )
}

fn document(value: &Value) -> Result<Done, Fault> {
    Ok(Done::Exit(
        format!("{}\n", json::line_sorted(value)).into_bytes(),
        0,
    ))
}

/// `bands` writes each band file the declaration renders, in the order rendered, through the path:
/// the write follows a link and keeps an existing file's inode and mode. A failed write ends the
/// command and leaves the files written before it.
fn bands(top: &Path) -> Result<Done, Fault> {
    for (path, text) in band_sources(&read_json(&top.join(EXPECTED))?)? {
        let path = top.join(path);
        std::fs::write(&path, &text).map_err(|error| {
            Error::Os(io::Error::new(
                error.kind(),
                format!("{}: {error}", path.display()),
            ))
        })?;
    }
    Ok(Done::Exit(Vec::new(), 0))
}

fn profiles(top: &Path) -> Result<Done, Fault> {
    let expected = declaration(top)?;
    let mut object = Object::new();
    for (name, members) in &expected.profiles {
        object.insert(name.as_str(), strings(members));
    }
    document(&Value::Object(object))
}

fn committed_document(top: &Path, evidence: &Path) -> Result<Done, Fault> {
    let paths: Vec<Text> = committed(top, &Evidence::new(evidence))?
        .iter()
        .map(|path| super::judge::relative(top, path))
        .collect::<Result<_, _>>()?;
    document(&Value::Array(
        paths.into_iter().map(Value::String).collect(),
    ))
}

fn derive_document(
    top: &Path,
    evidence: &Path,
    revision: &str,
    profile: &str,
) -> Result<Done, Fault> {
    let (report, receipt) = derive(top, evidence, Some(revision), Some(profile), &Host::Away)?;
    let mut object = Object::new();
    object.insert("report", report);
    object.insert("receipt", receipt);
    document(&Value::Object(object))
}

fn judged(
    top: &Path,
    evidence: &Path,
    revision: Option<&str>,
    profile: &str,
    host: &Host,
) -> Result<Done, Fault> {
    let (report, mut receipt) = derive(top, evidence, revision, Some(profile), host)?;
    let text = format!("{}\n", json::indented_by_nonfinite(&report, 2));
    write(&evidence.join("report.json"), &text)?;
    if let Value::Object(receipt) = &mut receipt
        && let Some(Value::Object(inputs)) = receipt.get_mut("inputs")
    {
        inputs.insert(
            "report.json",
            Value::String(Text::from(hexdigest(text.as_bytes()))),
        );
    }
    write(
        &evidence.join("receipt.json"),
        &format!("{}\n", json::indented_by_nonfinite(&receipt, 2)),
    )?;
    let code = match lookup(&report, "code")? {
        Some(Value::Integer(code)) => code.to_string().parse().unwrap_or(2),
        _ => 2,
    };
    let reason = match lookup(&report, "reason")? {
        Some(Value::String(reason)) if !reason.is_empty() => Some(reason.to_string()),
        _ => None,
    };
    let line = format!("{}\n", json::line_sorted(&report)).into_bytes();
    Ok(Done::Judged(line, code, reason))
}

fn write(path: &Path, text: &str) -> Result<(), Error> {
    write_receipt(path, text).map_err(|refusal| tool_failure(refusal.to_string()))
}

fn record(
    top: &Path,
    evidence: &Path,
    action: Option<&str>,
    spelled: &dyn Fn(&str) -> Option<String>,
    clock: &dyn Clock,
) -> Result<Done, Fault> {
    let given = |name: &str| spelled(name).filter(|value| !value.is_empty());
    let profile = given("--profile");
    let Some(action) = action.filter(|action| *action != "begin" || profile.is_some()) else {
        return Err(Fault::Usage(format!(
            "record needs one of the actions {}, and begin needs --profile NAME",
            ACTIONS.join(", ")
        )));
    };
    let (index, start) = (given("--index"), given("--start"));
    if (matches!(action, "batch" | "timeout") && index.is_none())
        || (action == "batch" && start.is_none())
    {
        let also = if action == "batch" {
            " and --start"
        } else {
            ""
        };
        return Err(Fault::Usage(format!("record {action} needs --index{also}")));
    }
    let (workers, cap, total) = (spelled("--workers"), given("--cap"), spelled("--total"));
    let Some(action) = Action::parse(action) else {
        return Err(Fault::Usage(format!(
            "record needs one of the actions {}, and begin needs --profile NAME",
            ACTIONS.join(", ")
        )));
    };
    let options = Record {
        action,
        profile: profile.as_deref(),
        evidence,
        workers: workers.as_deref(),
        cap: cap.as_deref(),
        total: total.as_deref(),
        index: index.as_deref(),
        start: start.as_deref(),
    };
    let mut printed = Vec::new();
    record_run(top, &options, clock, &mut printed)?;
    Ok(Done::Exit(printed, 0))
}

fn choice(what: &str, word: &str, choices: &[&str]) -> String {
    let choices: Vec<String> = choices
        .iter()
        .map(|choice| Text::from(*choice).repr())
        .collect();
    format!(
        "argument {what}: invalid choice: {} (choose from {})",
        Text::from(word).repr(),
        choices.join(", ")
    )
}

/// `split_action` reads `args` as `reader` does and returns the record action and the other
/// leftovers, in command-line order. An option of the table without `=` takes the next argument
/// where that argument reads as a value. The command is the first remaining value and the action the
/// second, with options allowed between them; every argument after the first `--` is a value. The
/// first `--` drops out where it stands directly before or behind the command or the action.
fn split_action(reader: &Reader, args: &[OsString]) -> (Option<OsString>, Vec<OsString>) {
    let mut left: Vec<(usize, bool)> = Vec::new();
    let mut end = None;
    let mut at = 0;
    while at < args.len() {
        let here = at;
        at += 1;
        if end.is_some() {
            left.push((here, true));
            continue;
        }
        match reader.reads(&args[here]) {
            Ok(Reads::End) => {
                end = Some(here);
                left.push((here, false));
            }
            Ok(Reads::Option) => {
                let explicit = args[here].as_bytes().contains(&b'=');
                let next = args.get(at).map(|next| reader.reads(next));
                if !explicit && matches!(next, Some(Ok(Reads::Value))) {
                    at += 1;
                }
            }
            Ok(Reads::Value) => left.push((here, true)),
            Ok(Reads::Unknown) | Err(_) => left.push((here, false)),
        }
    }
    let mut values = left.iter().filter(|(_, value)| *value).map(|(at, _)| *at);
    let (command, action) = (values.next(), values.next());
    let beside = |at: usize, of: Option<usize>| of.is_some_and(|of| at + 1 == of || of + 1 == at);
    let dropped = |at: usize| {
        Some(at) == command
            || Some(at) == action
            || (Some(at) == end && (beside(at, command) || beside(at, action)))
    };
    let rest = left
        .iter()
        .filter(|(at, _)| !dropped(*at))
        .map(|(at, _)| args[*at].clone())
        .collect();
    (action.map(|at| args[at].clone()), rest)
}

fn fault_words(error: &Error) -> String {
    match error {
        Error::Refusal(refusal) => refusal.reason().to_owned(),
        Error::Os(error) => error.to_string(),
        other => malformed(other),
    }
}

fn written(stream: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()
}

fn printed(out: &mut dyn Write, err: &mut dyn Write, bytes: &[u8]) -> u8 {
    if bytes.is_empty() {
        return 0;
    }
    match written(out, bytes) {
        Ok(()) => 0,
        Err(error) => {
            let line = format!("{TOOL}: standard output: {error}\n");
            let _ = written(err, line.as_bytes());
            STREAM_FAILED
        }
    }
}

fn refusal(err: &mut dyn Write, code: u8, text: &str) -> u8 {
    written(err, text.as_bytes()).map_or(STREAM_FAILED, |()| code)
}

fn refused_usage(reader: &Reader, err: &mut dyn Write, words: String) -> u8 {
    match reader.refuse::<()>(words) {
        Parsed::Refused { code, text } => refusal(err, code, &text),
        _ => unreachable!("refuse gives a refusal"),
    }
}

fn refused(err: &mut dyn Write, exit: u8, words: &str) -> u8 {
    refusal(err, exit, &format!("{TOOL}: {words}\n"))
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
