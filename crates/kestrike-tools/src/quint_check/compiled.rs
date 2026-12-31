//! `quint-check compiled` makes each TLA+ text of [`TEXTS`] again from its Quint module, takes the two modules
//! that the text extends out of Apalache's jar, [`quoted`], and compares each of these files with the one under
//! `tla/` byte for byte. What it makes stays under `--output`.

use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io;
use std::os::fd::AsFd;
use std::path::Path;
use std::process::Stdio;

use super::DISPATCH;
use super::run::{PortClaim, at, claim_port, clean_apalache, free_port, mkdir, plain, write_new};
use crate::fixtures::args::{Options, Parsed, parse};
use crate::fixtures::quint::{Failure, run as ran};
use crate::json::Value;
use crate::judge_quint::{REGISTRY, read_json};
use crate::process;
use crate::stream::emit;

const TOOL: &str = "quint-check compiled";
const ABOUT: &str =
    "Make the TLA+ texts of the Quint modules again and compare them with those under tla/.";
/// The modules that Quint's output extends beside TLC's own, by their names in [`LIBRARY`] of Apalache's jar.
const EXTENDED: [&str; 2] = ["Apalache.tla", "Variants.tla"];
const LIBRARY: &str = "tla2sany/StandardModules";
/// A link of [`EXTENDED`] to a code review, up to its number. No tracked file holds one, by the guide's
/// "Tracker references", so the committed copy names the work in its place, as a quotation does.
const REVIEW: &str = "https://github.com/tlaplus/tlaplus/pull/";
const REVIEWED: &str = "[a code review of the TLA+ tools]";

struct Text {
    /// The directory of the text, which holds its extended modules too, since TLC looks for them there.
    directory: &'static str,
    /// The Quint module, whose name the TLA+ module takes.
    main: &'static str,
    /// The case whose input texts hold `file`, so the compile reads what the case's own run reads.
    case: &'static str,
    file: &'static str,
    /// The definitions that the compile must keep: of an imported module, Quint writes out only what is named.
    invariants: Option<&'static str>,
}

const TEXTS: [Text; 2] = [
    Text {
        directory: "tla/suffixClosed",
        main: "suffixClosed",
        case: "suffix-closed-typecheck",
        file: "suffix.qnt",
        invariants: None,
    },
    Text {
        directory: "tla/suffixAttempt",
        main: "suffixCase",
        case: "suffix-attempt-safety",
        file: "case.qnt",
        invariants: Some("StaleAttemptServesNoHit,neverRecoveredOldBytesRefused"),
    },
];

/// `run` returns 0 where every file is the same, 1 behind one line for each file that differs or behind the one
/// line of a failure, 2 for a refused command line, and 120 where a stream takes no write.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let refused = |text: &str, code| emit(io::stderr().as_fd(), text).map_or(120, |()| code);
    let options = match parse(TOOL, ABOUT, args) {
        Parsed::Run(options) => options,
        Parsed::Help(help) => return emit(io::stdout().as_fd(), &help).map_or(120, |()| 0),
        Parsed::Refused { code, text } => return refused(&text, code),
    };
    match differences(top, &options) {
        Ok(lines) if lines.is_empty() => 0,
        Ok(lines) => refused(&lines.concat(), 1),
        Err(reason) => refused(&format!("{TOOL}: {reason}\n"), 1),
    }
}

fn differences(top: &Path, options: &Options) -> Result<Vec<String>, String> {
    let output = Path::new(&options.output);
    mkdir(output)?;
    let output = fs::canonicalize(output).map_err(|error| at(output, error))?;
    let jar = Path::new(&std::env::var_os("QUINT_HOME").ok_or("QUINT_HOME is unset")?)
        .join(format!("apalache-dist-{}", declared_apalache(top)?))
        .join("apalache/lib/apalache.jar");
    let source = top.join("quint");
    let mut lines = Vec::new();
    for text in &TEXTS {
        let made = output.join(text.main);
        mkdir(&made)?;
        extended(&jar, &made)?;
        compiled(&options.quint, &source, text, &made)?;
        let module = format!("{}.tla", text.main);
        for name in [module.as_str()].iter().chain(&EXTENDED) {
            let held = top.join(text.directory).join(name);
            let made = made.join(name);
            if let Some(line) = differing(&read(&held)?, &read(&made)?) {
                lines.push(format!(
                    "{}/{name}: line {line} differs from the text made again, {}\n",
                    text.directory,
                    made.display()
                ));
            }
        }
    }
    Ok(lines)
}

fn start(program: &OsStr, args: &[OsString], made: &Path, printed: &Path) -> Result<(), String> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(printed)
        .map_err(|error| at(printed, error))?;
    let stdout = || file.try_clone().map_or_else(|_| Stdio::null(), Stdio::from);
    ran(program, args, made, stdout, None).map_err(|failure| {
        let said = match failure {
            Failure::Start(error) => format!("did not start: {error}"),
            Failure::Exit(status) => format!("ended with {status}"),
            other => other.to_string(),
        };
        format!("{} {said}", program.display())
    })
}

fn extended(jar: &Path, made: &Path) -> Result<(), String> {
    let mut args: Vec<OsString> = vec!["--extract".into(), "--file".into(), jar.into()];
    args.extend(EXTENDED.map(|name| format!("{LIBRARY}/{name}").into()));
    start("jar".as_ref(), &args, made, &made.join("jar.txt"))?;
    for name in EXTENDED {
        let taken = made.join(LIBRARY).join(name);
        let module = String::from_utf8(read(&taken)?).map_err(|error| at(&taken, error))?;
        write_new(&made.join(name), quoted(&module).as_bytes(), false)?;
    }
    Ok(())
}

/// `module` with [`REVIEWED`] in the place of each link to a code review.
fn quoted(module: &str) -> String {
    let mut parts = module.split(REVIEW);
    let mut quoted = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        quoted.push_str(REVIEWED);
        quoted.push_str(part.trim_start_matches(|digit: char| digit.is_ascii_digit()));
    }
    quoted
}

fn compiled(quint: &OsStr, source: &Path, text: &Text, made: &Path) -> Result<(), String> {
    let loaded = DISPATCH
        .load_chosen(source, &[text.case])
        .map_err(|refusal| refusal.0)?;
    let case = loaded
        .cases()
        .iter()
        .find(|case| case.fields().name == text.case)
        .ok_or_else(|| format!("no Quint case is named {}", text.case))?;
    let inputs = loaded.dispatch().inputs(case, source);
    for (name, input) in &inputs.map_err(|refusal| refusal.0)? {
        write_new(&made.join(plain(name)?), input.as_bytes(), false)?;
    }
    let claim = claim_port(free_port, &process::INTERRUPT)
        .map_err(|error| format!("cannot claim a loopback port: {error}"))?;
    let PortClaim::Claimed(port, _held) = claim else {
        return Err("a signal came ahead of the compile".into());
    };
    let mut args: Vec<OsString> = ["compile", "--target", "tlaplus", "--main", text.main]
        .map(OsString::from)
        .into();
    if let Some(invariants) = text.invariants {
        args.extend(["--invariant", invariants].map(OsString::from));
    }
    args.extend([
        "--server-endpoint".into(),
        format!("localhost:{port}").into(),
        text.file.into(),
    ]);
    let printed = made.join("quint.txt");
    start(quint, &args, made, &printed)?;
    clean_apalache(made)?;
    let output = String::from_utf8(read(&printed)?).map_err(|error| at(&printed, error))?;
    let module = module(&output, text.main)
        .ok_or_else(|| at(&printed, format!("Quint wrote no module {}", text.main)))?;
    write_new(
        &made.join(format!("{}.tla", text.main)),
        module.as_bytes(),
        false,
    )
}

fn module<'t>(output: &'t str, main: &str) -> Option<&'t str> {
    let mut at = 0;
    let mut opened = None;
    for line in output.split_inclusive('\n') {
        let start = at;
        at += line.len();
        if opened.is_none()
            && line.starts_with("----")
            && line.contains(&format!(" MODULE {main} "))
        {
            opened = Some(start);
        } else if line.starts_with("====")
            && let Some(opened) = opened
        {
            return Some(&output[opened..at]);
        }
    }
    None
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| at(path, error))
}

fn differing(held: &[u8], made: &[u8]) -> Option<usize> {
    let same = held
        .iter()
        .zip(made)
        .take_while(|(held, made)| held == made)
        .count();
    (held != made).then(|| 1 + made[..same].iter().filter(|&&byte| byte == b'\n').count())
}

fn declared_apalache(top: &Path) -> Result<String, String> {
    let registry = read_json(top, Path::new(REGISTRY))
        .map_err(|error| error.to_string())?
        .0;
    match registry.get("apalache") {
        Some(Value::Object(apalache)) => match apalache.get("version") {
            Some(Value::String(version)) => version.to_str().map(str::to_owned),
            _ => None,
        },
        _ => None,
    }
    .ok_or_else(|| format!("{REGISTRY} declares no version of apalache as a string"))
}
