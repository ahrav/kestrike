//! One library entry serves the tag comparison scan's commands. [`run`] parses its arguments before
//! any read. `limits`, `select` and `identity` print or write the build's facts; `scan` records each
//! site's extent and judges it; `judge` judges recorded evidence; `derive` and `callers-gaps` print
//! one JSON document each, on standard output alone.
//!
//! A refusal prints `scan-tag-compare: refused: <sentence>` and exits 2, a fault prints
//! `scan-tag-compare: <statement>` and exits 1, and a failed write of a standard stream exits 120.
//! A file written before a refusal keeps its new bytes.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use super::record::record_extents;
use super::run::{
    DECLARATION, LIMITS, callers_gaps, derive, identity, load_declaration, pure, read_text,
    refusal, sha256_file,
};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Values, Word, any};
use crate::environ::Environ;
use crate::hit_gate::write_receipt;
use crate::json::{self, Object, Value};
use crate::scan_barriers::{End as Stop, git_revision, select};
use crate::stream::Unbuffered;
use crate::text::Text;

const TOOL: &str = "scan-tag-compare";
const STREAM_FAILED: u8 = 120;

const HELP: &str = concat!(
    "usage: scan-tag-compare [-h] {limits,select,identity,scan,judge,derive,callers-gaps} ...\n\n",
    "Inspect the linked tag comparison's control flow.\n\n",
    "positional arguments:\n",
    "  {limits,select,identity,scan,judge,derive,callers-gaps}\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
);
const LIMITS_HELP: &str = concat!(
    "usage: scan-tag-compare limits [-h]\n\n",
    "optional arguments:\n",
    "  -h, --help  show this help message and exit\n",
);
const SELECT_HELP: &str = concat!(
    "usage: scan-tag-compare select [-h] --cargo-json CARGO_JSON\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --cargo-json CARGO_JSON\n",
);
const IDENTITY_HELP: &str = concat!(
    "usage: scan-tag-compare identity [-h] --cargo-json CARGO_JSON --target-features TARGET_FEATURES ",
    "--pins PINS --output OUTPUT\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --cargo-json CARGO_JSON\n",
    "  --target-features TARGET_FEATURES\n",
    "  --pins PINS\n",
    "  --output OUTPUT\n",
);
const SCAN_HELP: &str = concat!(
    "usage: scan-tag-compare scan [-h] --executable EXECUTABLE --evidence EVIDENCE [--objdump OBJDUMP] ",
    "[--demangler DEMANGLER]\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --executable EXECUTABLE\n",
    "  --evidence EVIDENCE\n",
    "  --objdump OBJDUMP\n",
    "  --demangler DEMANGLER\n",
);
const JUDGE_HELP: &str = concat!(
    "usage: scan-tag-compare judge [-h] --evidence EVIDENCE [--revision REVISION]\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --evidence EVIDENCE\n",
    "  --revision REVISION\n",
);
const DERIVE_HELP: &str = concat!(
    "usage: scan-tag-compare derive [-h] --evidence EVIDENCE [--revision REVISION]\n\n",
    "Print the report and the receipt the evidence supports as one JSON object.\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --evidence EVIDENCE\n",
    "  --revision REVISION\n",
);
const CALLERS_HELP: &str = concat!(
    "usage: scan-tag-compare callers-gaps [-h] --evidence EVIDENCE -- [NAME ...]\n\n",
    "Print the gaps of the recorded callers' run against the names as one JSON array.\n\n",
    "optional arguments:\n",
    "  -h, --help            show this help message and exit\n",
    "  --evidence EVIDENCE\n",
);

const HELP_ROW: Opt = Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
};
const LIMITS_OPTIONS: [Opt; 1] = [HELP_ROW];
const SELECT: [Opt; 2] = [HELP_ROW, value(&["--cargo-json"], true)];
const IDENTITY: [Opt; 5] = [
    HELP_ROW,
    value(&["--cargo-json"], true),
    value(&["--target-features"], true),
    value(&["--pins"], true),
    value(&["--output"], true),
];
const SCAN: [Opt; 5] = [
    HELP_ROW,
    value(&["--executable"], true),
    value(&["--evidence"], true),
    value(&["--objdump"], false),
    value(&["--demangler"], false),
];
const JUDGE: [Opt; 3] = [
    HELP_ROW,
    value(&["--evidence"], true),
    value(&["--revision"], false),
];
const CALLERS: [Opt; 2] = [HELP_ROW, value(&["--evidence"], true)];

const fn value(names: &'static [&'static str], required: bool) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required,
            check: any,
        },
    }
}

fn word(
    word: &'static str,
    tool: &'static str,
    help: &'static str,
    options: &'static [Opt],
) -> Word<'static> {
    Word {
        word,
        reader: Reader::new(tool, usage(help), help, Prefixes::Select, options),
    }
}

fn usage(help: &str) -> &str {
    help.split_once("\n\n").map_or(help, |(usage, _)| usage)
}

/// `run` runs the command of `args`, the arguments behind the program's name, in this process's
/// environment with its standard streams. The declaration and the committed inputs stand under
/// `top`, and `run` opens each argument path as given.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    command(
        top,
        args,
        &std::env::vars_os().collect(),
        &mut Unbuffered(stdout.as_fd()),
        &mut Unbuffered(stderr.as_fd()),
    )
}

struct Done {
    out: Vec<u8>,
    err: String,
    code: u8,
}

fn shown(text: &Text) -> String {
    text.code_points()
        .map(|code| match char::from_u32(code) {
            Some(scalar) => scalar.to_string(),
            None => format!("\\u{code:04x}"),
        })
        .collect()
}

fn written(stream: &mut dyn Write, text: &[u8]) -> io::Result<()> {
    stream.write_all(text)?;
    stream.flush()
}

pub(super) fn command(
    top: &Path,
    args: &[OsString],
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let ends = args.iter().position(|arg| arg == "--");
    let (head, names) = match ends {
        Some(at) if args.first().is_some_and(|word| word == "callers-gaps") => {
            (&args[..at], &args[at + 1..])
        }
        _ => (args, &[][..]),
    };
    let words = [
        word(
            "limits",
            "scan-tag-compare limits",
            LIMITS_HELP,
            &LIMITS_OPTIONS,
        ),
        word("select", "scan-tag-compare select", SELECT_HELP, &SELECT),
        word(
            "identity",
            "scan-tag-compare identity",
            IDENTITY_HELP,
            &IDENTITY,
        ),
        word("scan", "scan-tag-compare scan", SCAN_HELP, &SCAN),
        word("judge", "scan-tag-compare judge", JUDGE_HELP, &JUDGE),
        word("derive", "scan-tag-compare derive", DERIVE_HELP, &JUDGE),
        word(
            "callers-gaps",
            "scan-tag-compare callers-gaps",
            CALLERS_HELP,
            &CALLERS,
        ),
    ];
    let done = match Commands::new(TOOL, usage(HELP), HELP, &words).parse(head) {
        Parsed::Help(text) => Done {
            out: text.into_bytes(),
            err: String::new(),
            code: 0,
        },
        Parsed::Refused { code, text } => Done {
            out: Vec::new(),
            err: text,
            code,
        },
        Parsed::Run((at, values)) => {
            match commanded(top, words[at].word, &values, names, environ) {
                Ok(done) => done,
                Err(Stop::Refused(refusal)) => Done {
                    out: Vec::new(),
                    err: format!("{TOOL}: refused: {}\n", shown(refusal.sentence())),
                    code: 2,
                },
                Err(Stop::Fault(fault)) => Done {
                    out: Vec::new(),
                    err: format!("{TOOL}: {}\n", shown(fault.statement())),
                    code: 1,
                },
            }
        }
    };
    if !done.out.is_empty()
        && let Err(error) = written(out, &done.out)
    {
        let _ = written(
            err,
            format!("{TOOL}: standard output: {error}\n").as_bytes(),
        );
        return STREAM_FAILED;
    }
    if !done.err.is_empty() && written(err, done.err.as_bytes()).is_err() {
        return STREAM_FAILED;
    }
    done.code
}

fn given(values: &Values, name: &str) -> OsString {
    values.get(name).unwrap_or_default().to_owned()
}

fn words_of(values: &Values, name: &str, default: &str) -> Vec<OsString> {
    let spelled = values
        .get(name)
        .map_or_else(|| Text::from(default), Text::from_os);
    spelled
        .split()
        .iter()
        .map(|word| word.to_os().expect("a word of an argument has its bytes"))
        .collect()
}

fn lossy_lines(path: &Path) -> Result<Vec<String>, Stop> {
    let bytes = std::fs::read(path).map_err(|error| refusal(super::run::os_error(&error, path)))?;
    let text = Text::from(crate::text::newlines(
        String::from_utf8_lossy(&bytes).into_owned(),
    ));
    Ok(text
        .splitlines()
        .iter()
        .map(|line| {
            line.to_str()
                .expect("a lossy decode holds scalars")
                .to_owned()
        })
        .collect())
}

fn publish(path: &Path, text: &str) -> Result<(), Stop> {
    write_receipt(path, text).map_err(|refused| refusal(refused.sentence().clone()))
}

fn revision(top: &Path, environ: &Environ) -> Result<Option<Text>, Stop> {
    Ok(git_revision(top, environ)?.map(Text::from))
}

fn commanded(
    top: &Path,
    word: &str,
    values: &Values,
    names: &[OsString],
    environ: &Environ,
) -> Result<Done, Stop> {
    let printed = |out: String| Done {
        out: out.into_bytes(),
        err: String::new(),
        code: 0,
    };
    match word {
        "limits" => Ok(printed(LIMITS.map(|limit| format!("{limit}\n")).concat())),
        "select" => {
            let lines = lossy_lines(Path::new(&given(values, "--cargo-json")))?;
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            let chosen = select(&lines)?;
            let mut bytes = chosen
                .to_os()
                .expect("a selected path has its bytes")
                .into_vec();
            bytes.push(b'\n');
            Ok(Done {
                out: bytes,
                err: String::new(),
                code: 0,
            })
        }
        "identity" => {
            let lines = lossy_lines(Path::new(&given(values, "--cargo-json")))?;
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            let pins_path = PathBuf::from(given(values, "--pins"));
            let pins = read_text(&pins_path).map_err(|unread| refusal(unread.sentence()))?;
            let pins = Text::from(pins.as_str()).splitlines();
            let features = Text::from_os(&given(values, "--target-features"));
            let record = identity(&lines, &features, pins, top, environ)?;
            let text = format!("{}\n", json::indented_in_order(&record));
            publish(Path::new(&given(values, "--output")), &text)?;
            Ok(printed(String::new()))
        }
        "scan" => {
            let evidence = PathBuf::from(given(values, "--evidence"));
            let declaration = load_declaration(&top.join(DECLARATION))?;
            let extents = record_extents(
                &given(values, "--executable"),
                &declaration.sites,
                &words_of(values, "--objdump", "llvm-objdump"),
                &words_of(values, "--demangler", "llvm-cxxfilt"),
                environ,
            )?;
            let text = format!("{}\n", json::indented_by_nonfinite(&extents, 2));
            publish(&pure(&evidence).join("extents.json"), &text)?;
            let revision = revision(top, environ)?;
            judgment(&evidence, revision.as_ref(), top, environ)
        }
        "judge" => {
            let evidence = PathBuf::from(given(values, "--evidence"));
            let revision = match values.get("--revision") {
                Some(given) if !given.is_empty() => Some(Text::from_os(given)),
                _ => revision(top, environ)?,
            };
            judgment(&evidence, revision.as_ref(), top, environ)
        }
        "derive" => {
            let evidence = PathBuf::from(given(values, "--evidence"));
            let revision = values.get("--revision").map(Text::from_os);
            let (report, receipt) = derive(&evidence, revision.as_ref(), top, environ)?;
            let mut document = Object::new();
            document.insert("report", Value::Object(report));
            document.insert("receipt", Value::Object(receipt));
            Ok(printed(format!(
                "{}\n",
                json::text(&Value::Object(document))
            )))
        }
        "callers-gaps" => {
            let evidence = pure(Path::new(&given(values, "--evidence")));
            let names: Vec<Text> = names.iter().map(|name| Text::from_os(name)).collect();
            let gaps = callers_gaps(&evidence, &names)?;
            let document = Value::Array(gaps.into_iter().map(Value::String).collect());
            Ok(printed(format!("{}\n", json::text(&document))))
        }
        other => unreachable!("the reader returns a word of `command`'s table, not {other}"),
    }
}

fn judgment(
    evidence: &Path,
    revision: Option<&Text>,
    top: &Path,
    environ: &Environ,
) -> Result<Done, Stop> {
    let (report, mut receipt) = derive(evidence, revision, top, environ)?;
    let evidence = pure(evidence);
    let report_path = evidence.join("report.json");
    let report_value = Value::Object(report);
    publish(
        &report_path,
        &format!("{}\n", json::indented_by_nonfinite(&report_value, 2)),
    )?;
    let digest = sha256_file(&report_path)?;
    if let Some(Value::Object(inputs)) = receipt.get_mut("inputs") {
        inputs.insert("report.json", Value::String(digest.into()));
    }
    publish(
        &evidence.join("receipt.json"),
        &format!(
            "{}\n",
            json::indented_by_nonfinite(&Value::Object(receipt), 2)
        ),
    )?;
    let Value::Object(report) = report_value else {
        unreachable!("the report is an object")
    };
    let mut err = String::new();
    if let Some(Value::Array(sites)) = report.get("sites") {
        for site in sites {
            let Value::Object(site) = site else { continue };
            let text = |key: &str| {
                site.get(key)
                    .map_or_else(|| Text::from("None"), crate::python::str_of)
            };
            let mut line = Text::from(format!("{TOOL}: "));
            line.push_text(&text("site"));
            line.push_str(": ");
            line.push_text(&text("verdict"));
            line.push_str(", expected ");
            line.push_text(&text("expect"));
            if site.get("reason").is_some_and(crate::python::truthy) {
                line.push_str(" (");
                line.push_text(&text("reason"));
                line.push_str(")");
            }
            err.push_str(&shown(&line));
            err.push('\n');
        }
    }
    if let Some(reason) = report
        .get("reason")
        .filter(|reason| crate::python::truthy(reason))
    {
        err.push_str(&format!(
            "{TOOL}: {}\n",
            shown(&crate::python::str_of(reason))
        ));
    }
    let code = match report.get("code") {
        Some(Value::Integer(code)) => code.to_string().parse().unwrap_or(2),
        _ => 2,
    };
    Ok(Done {
        out: Vec::new(),
        err,
        code,
    })
}
