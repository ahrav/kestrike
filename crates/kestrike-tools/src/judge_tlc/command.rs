//! One library entry serves the TLC judge's commands `identity`, `judge`, `pins`, `derive`,
//! `profile-cases` and `model-files`. [`run`] parses its arguments before any file read. A help request
//! writes its help text and returns 0, and a usage fault writes its refusal and returns 2. A command
//! writes its output once, after its reads and checks: at exit 0 the command writes to standard output
//! alone, and a refusal is one message `judge-tlc: <words>` ending in one line feed on standard error.
//! If a write of a standard stream fails, [`run`] returns 120.
//!
//! `identity` trusts the paths `--java` and `--jar` name and the directory `--evidence` names, which it
//! makes and writes. `judge` trusts the directory `--evidence` names, which it reads and writes.

use std::env::consts::ARCH;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use super::contract::profile_cases;
use super::derive::derive;
use super::identity::identity;
use super::installed::installed;
use super::pins::pins;
use super::registry::{model_digests, model_files, registry};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Reads, any, unrecognized};
use crate::environ::Environ;
use crate::genmc::refusal::{Error, tool_failure};
use crate::git::git_spawned;
use crate::hit_gate::write_receipt;
use crate::json::{self, Object, Value};
use crate::paths::pure_os;
use crate::process::{Interrupt, captured_within, refuse_ignored_sigchld};
use crate::python;
use crate::stream::Unbuffered;
use crate::text::Text;
use crate::tla_check;

const TOOL: &str = "judge-tlc";
const STREAM_FAILED: u8 = 120;
const WORDS: [&str; 7] = [
    "installed",
    "identity",
    "judge",
    "pins",
    "derive",
    "profile-cases",
    "model-files",
];

/// The seconds `git rev-parse HEAD` has to exit with both streams at their end.
pub const GIT_REVISION_SECONDS: u64 = 60;

const HELP: &str = concat!(
    "usage: judge-tlc [-h] [--profile {pr,scheduled}] [--jdk JDK] [--java JAVA]\n",
    "                 [--jar JAR] [--evidence EVIDENCE] [--revision REVISION]\n",
    "                 {installed,identity,judge,pins,derive,profile-cases,model-files}\n\n",
    "Pin the TLC installation and judge a profile of TLA+ cases.\n\n",
    "positional arguments:\n",
    "  {installed,identity,judge,pins,derive,profile-cases,model-files}\n",
    "    installed          hold the JDK tree and the jar to the registry, starting neither\n",
    "    identity           record java -version, the JDK tree, the jar and the models\n",
    "    judge              judge a run's evidence; write report.json and receipt.json\n",
    "    pins               print the registry entry of each case of a credited run\n",
    "    derive             print the report and the receipt of a run, writing no file\n",
    "    profile-cases      print the names of a profile's cases\n",
    "    model-files        print the committed model files under the top\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --profile {pr,scheduled}\n",
    "  --jdk JDK\n",
    "  --java JAVA\n",
    "  --jar JAR\n",
    "  --evidence EVIDENCE\n",
    "  --revision REVISION\n",
    "\n",
    "exits: 0 credited or done, 1 outcome mismatch, 2 tool failure, drift or usage fault,\n",
    "3 incomplete, 120 a failed write of a standard stream.\n",
);

const OPTIONS: [Opt; 8] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["command"],
        kind: Kind::Positional,
    },
    Opt {
        names: &["--profile"],
        kind: Kind::Value {
            required: false,
            check: profile_choice,
        },
    },
    value(&["--jdk"]),
    value(&["--java"]),
    value(&["--jar"]),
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

fn profile_choice(value: &Text) -> Result<(), String> {
    match value.to_str() {
        Some("pr" | "scheduled" | "--") => Ok(()),
        _ => Err(format!(
            "invalid choice: {} (choose from 'pr', 'scheduled')",
            value.repr()
        )),
    }
}

fn usage(help: &str) -> &str {
    help.split_once("\n\n").map_or(help, |(usage, _)| usage)
}

/// `run` parses `args`, the arguments behind the program's name, and runs the command with the
/// process's environment, standard output and standard error, the registry and the models under `top`.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let environ: Environ = std::env::vars_os().collect();
    command(
        top,
        args,
        &environ,
        Duration::from_secs(GIT_REVISION_SECONDS),
        &mut Unbuffered(stdout.as_fd()),
        &mut Unbuffered(stderr.as_fd()),
    )
}

pub(crate) fn command(
    top: &Path,
    args: &[OsString],
    environ: &Environ,
    git_limit: Duration,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let reader = Reader::new(TOOL, usage(HELP), HELP, Prefixes::Select, &OPTIONS);
    let values = match parse(&reader, args) {
        Parsed::Run(values) => values,
        Parsed::Help(text) => return printed(out, err, text.as_bytes()),
        Parsed::Refused { code, text } => {
            return written(err, text.as_bytes()).map_or(STREAM_FAILED, |()| code);
        }
    };
    let option = |name: &str| values.get(name).unwrap_or_default();
    let path = |name: &str| PathBuf::from(OsStr::from_bytes(&pure_os(option(name).as_bytes())));
    let profile = Text::from_os(option("--profile")).to_string();
    match option("command").as_bytes() {
        b"installed" => {
            let (jdk, jar) = (Path::new(option("--jdk")), Path::new(option("--jar")));
            let done = installed(top, ARCH, jdk, jar);
            done.map_or_else(|error| refused(err, 2, &error.to_string()), |()| 0)
        }
        b"identity" => {
            let done = identity(
                top,
                Path::new(option("--java")),
                Path::new(option("--jar")),
                &path("--evidence"),
                environ,
            );
            match done {
                Ok(()) => 0,
                Err(error @ (Error::Refusal(_) | Error::Os(_) | Error::Key(_))) => {
                    refused(err, 2, &error.to_string())
                }
                Err(error) => refused(err, 1, &error.to_string()),
            }
        }
        b"pins" => match pins(top, &path("--evidence")) {
            Ok(lines) => printed(out, err, format!("{lines}\n").as_bytes()),
            Err(Error::Refusal(refusal)) => refused(err, refusal.code().exit(), refusal.reason()),
            Err(error @ (Error::Os(_) | Error::Runtime(_))) => refused(err, 1, &error.to_string()),
            Err(error) => refused(err, 2, &format!("malformed evidence: {error}")),
        },
        b"judge" => judge(
            top,
            &path("--evidence"),
            values.get("--revision"),
            &profile,
            environ,
            git_limit,
            out,
            err,
        ),
        b"derive" => {
            let revision = values.get("--revision").map(Text::from_os);
            let document = derive(
                top,
                &path("--evidence"),
                revision.as_ref(),
                &profile,
                false,
                environ,
            )
            .map(|(report, receipt)| {
                let mut pair = Object::new();
                pair.insert("report", report);
                pair.insert("receipt", receipt);
                json::line_sorted(&Value::Object(pair)) + "\n"
            });
            document_end(out, err, document)
        }
        b"profile-cases" => document_end(out, err, names(top, &profile)),
        b"model-files" => document_end(out, err, files(top)),
        _ => refused(err, 2, "the command is no word of the judge"),
    }
}

fn document_end(out: &mut dyn Write, err: &mut dyn Write, document: Result<String, Error>) -> u8 {
    match document {
        Ok(text) => printed(out, err, text.as_bytes()),
        Err(error) => refused(err, 2, &error.to_string()),
    }
}

fn array(items: impl IntoIterator<Item = Text>) -> String {
    json::line(&Value::Array(
        items.into_iter().map(Value::String).collect(),
    )) + "\n"
}

fn names(top: &Path, profile: &str) -> Result<String, Error> {
    let (declared, _) = registry(top)?;
    let models = model_digests(top)?;
    let selected = profile_cases(
        &declared,
        profile,
        &tla_check::cases(),
        &models,
        &top.join("tla"),
    )?;
    Ok(array(selected.into_keys().map(Text::from)))
}

fn files(top: &Path) -> Result<String, Error> {
    let listed = model_files(top)?;
    let relative = listed.iter().map(|path| {
        let below = path.strip_prefix(top).unwrap_or(path);
        Text::from_os(below.as_os_str())
    });
    Ok(array(relative))
}

fn given(spelled: Option<&OsStr>) -> bool {
    spelled.is_some_and(|spelled| !spelled.is_empty() && spelled != "--")
}

fn parse(reader: &Reader, args: &[OsString]) -> Parsed {
    let classified = args
        .iter()
        .take_while(|arg| *arg != "--")
        .all(|arg| reader.reads(arg).is_ok());
    if let Some(word) = word_at(reader, args).filter(|word| classified && !known(word)) {
        return reader.refuse(choice(word));
    }
    let (values, extras) = match reader.parse_known(args) {
        Parsed::Run(parsed) => parsed,
        Parsed::Help(text) => return Parsed::Help(text),
        Parsed::Refused { code, text } => return Parsed::Refused { code, text },
    };
    let word = values.get("command").unwrap_or_default();
    if !known(word) {
        return reader.refuse(choice(word));
    }
    if !extras.is_empty() {
        return reader.refuse(unrecognized(&extras));
    }
    let has = |name: &str| given(values.get(name));
    let needs = match word.as_bytes() {
        b"installed" => has("--jdk") && has("--jar"),
        b"identity" => has("--evidence") && has("--java") && has("--jar"),
        b"judge" => has("--evidence") && has("--profile"),
        b"pins" => has("--evidence"),
        b"derive" => has("--evidence") && has("--profile") && has("--revision"),
        b"profile-cases" => has("--profile"),
        _ => true,
    };
    if !needs {
        return reader.refuse(format!(
            "{} needs its arguments; see the usage",
            Text::from_os(word)
        ));
    }
    Parsed::Run(values)
}

/// `word_at` returns the first argument that reads as a value and that no option ahead of it takes,
/// where every option ahead of it takes its value and none asks for help.
fn word_at<'a>(reader: &Reader, args: &'a [OsString]) -> Option<&'a OsStr> {
    let mut taking = false;
    for arg in args {
        let name = arg
            .as_bytes()
            .split(|&byte| byte == b'=')
            .next()
            .unwrap_or_default();
        let helps = name.starts_with(b"-h") || (name.len() > 2 && b"--help".starts_with(name));
        match reader.reads(arg) {
            Ok(Reads::Value) if taking => taking = false,
            Ok(Reads::Value) => return Some(arg),
            Ok(Reads::Option) if !taking && !helps => taking = name.len() == arg.len(),
            Ok(Reads::Unknown) if !taking => {}
            _ => return None,
        }
    }
    None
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

fn revision(top: &Path, environ: &Environ, limit: Duration) -> Result<Option<Text>, Error> {
    refuse_ignored_sigchld().map_err(tool_failure)?;
    let environ = crate::kani::top::bounded(top, environ).map_err(tool_failure)?;
    let child = git_spawned(&environ, |git| {
        git.arg("-C")
            .arg(top)
            .args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .map_err(|error| Error::Runtime(format!("git cannot start: {error}")))?;
    let interrupt = Interrupt::new();
    let output = match captured_within(child, limit, &interrupt) {
        Ok(Ok(Some(output))) => output,
        Ok(Ok(None)) => {
            return Err(tool_failure(format!(
                "git rev-parse did not end within {} seconds",
                limit.as_secs()
            )));
        }
        Ok(Err(error)) => return Err(Error::Os(error)),
        Err(stop) => {
            return Err(tool_failure(format!(
                "the signal {} ended the wait for git rev-parse",
                stop.0
            )));
        }
    };
    let printed = String::from_utf8(output.stdout)
        .map_err(|_| Error::Runtime("git rev-parse printed bytes that are not UTF-8".to_owned()))?;
    String::from_utf8(output.stderr).map_err(|_| {
        Error::Runtime("git rev-parse wrote standard error that is not UTF-8".to_owned())
    })?;
    let stripped = Text::from(crate::text::newlines(printed)).strip();
    Ok((output.status.success() && !stripped.is_empty()).then_some(stripped))
}

#[allow(clippy::too_many_arguments)]
fn judge(
    top: &Path,
    evidence: &Path,
    given_revision: Option<&OsStr>,
    profile: &str,
    environ: &Environ,
    git_limit: Duration,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let revision = match given_revision.filter(|spelled| given(Some(spelled))) {
        Some(spelled) => Ok(Some(Text::from_os(spelled))),
        None => revision(top, environ, git_limit),
    };
    let written_documents = revision.and_then(|revision| {
        let (report, receipt) = derive(top, evidence, revision.as_ref(), profile, true, environ)?;
        write_documents(evidence, &report, receipt)?;
        Ok(report)
    });
    let report = match written_documents {
        Ok(report) => report,
        Err(error @ (Error::Refusal(_) | Error::Os(_) | Error::Key(_))) => {
            return refused(err, 2, &error.to_string());
        }
        Err(error) => return refused(err, 1, &error.to_string()),
    };
    let line = json::line_sorted(&report) + "\n";
    if let Err(error) = written(out, line.as_bytes()) {
        let _ = written(
            err,
            format!("{TOOL}: standard output: {error}\n").as_bytes(),
        );
        return STREAM_FAILED;
    }
    let (code, reason) = match &report {
        Value::Object(report) => (report.get("code").cloned(), report.get("reason").cloned()),
        _ => (None, None),
    };
    let code = match code {
        Some(Value::Integer(code)) => code.to_string().parse().unwrap_or(2),
        _ => 2,
    };
    match reason {
        Some(reason) if python::truthy(&reason) => {
            let words = python::str_of(&reason).to_string();
            refused(err, code, &words)
        }
        _ => code,
    }
}

fn write_documents(evidence: &Path, report: &Value, mut receipt: Value) -> Result<(), Error> {
    let write = |name: &str, value: &Value| {
        let text = json::indented_by_nonfinite(value, 2) + "\n";
        write_receipt(&evidence.join(name), &text)
            .map(|()| text)
            .map_err(|refusal| tool_failure(refusal.to_string()))
    };
    let text = write("report.json", report)?;
    if let Value::Object(receipt) = &mut receipt
        && let Some(Value::Object(inputs)) = receipt.get_mut("inputs")
    {
        inputs.insert(
            "report.json",
            Value::String(Text::from(python::hexdigest(text.as_bytes()))),
        );
    }
    write("receipt.json", &receipt).map(drop)
}

fn written(stream: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()
}

/// `printed` writes `bytes` to `out` and returns 0, or writes the write's error to `err` and returns
/// 120.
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

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
