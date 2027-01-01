//! `quint-check compiled` makes each TLA+ text of [`TEXTS`] again from its Quint module, takes the two modules
//! that the text extends out of Apalache's jar, [`quoted`], and compares each of these six files with the one
//! under `tla/` byte for byte. It reads the working tree, and neither the configurations beside the texts nor
//! another file there. What it makes stays under `--output`.

use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::Path;
use std::process::Command;

use super::DISPATCH;
use super::run::{PortClaim, at, claim_port, clean_apalache, free_port, mkdir, plain, write_new};
use crate::environ::Environ;
use crate::fixtures::args::{Options, Parsed, parse};
use crate::judge_quint::declared_version;
use crate::process::{self, Overlong};
use crate::stream::emit;

#[cfg(test)]
#[path = "compiled_tests.rs"]
mod tests;

const TOOL: &str = "quint-check compiled";
const ABOUT: &str =
    "Make the TLA+ texts of the Quint modules again and compare them with those under tla/.";
/// The modules that Quint's output extends beside TLC's own, by their names in [`LIBRARY`] of Apalache's jar.
const EXTENDED: [&str; 2] = ["Apalache.tla", "Variants.tla"];
const LIBRARY: &str = "tla2sany/StandardModules";
/// The module of [`EXTENDED`] with one line that links a code review, and that line up to the review's number. No
/// tracked file holds such a link, by the guide's "Tracker references", so the committed copy holds [`NAMING`]
/// in the line's place.
const LINKED: &str = "Variants.tla";
const LINKING: &str = "    \\* See the discussion in https://github.com/tlaplus/tlaplus/pull/";
const NAMING: &str =
    "    \\* See the discussion in [a code review of the TLA+ tools; this line was changed here]\n";

/// How a start takes the copy of its output file's descriptor, `File::try_clone` in the command.
type Copied = fn(&File) -> io::Result<File>;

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

/// `run` returns 0 where every file is the same, 1 behind one line for each file that differs and the one line of
/// a failure, 2 for a refused command line, and 120 where a stream takes no write. The line of a file stands
/// ahead of the next text's compile, so a failure there hides no difference found.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (out, err) = (io::stdout(), io::stderr());
    answered(top, args, File::try_clone, [out.as_fd(), err.as_fd()])
}

/// [`run`] with `copied` as the copier of every start and `out` and `err` as the two streams.
fn answered(top: &Path, args: &[OsString], copied: Copied, [out, err]: [BorrowedFd; 2]) -> u8 {
    let refused = |text: &str, code| emit(err, text).map_or(120, |()| code);
    let options = match parse(TOOL, ABOUT, args) {
        Parsed::Run(options) => options,
        Parsed::Help(help) => return emit(out, &help).map_or(120, |()| 0),
        Parsed::Refused { code, text } => return refused(&text, code),
    };
    let mut code = 0;
    let differs = |line: String| code = refused(&line, 1).max(code);
    match compare(top, &options, copied, differs) {
        Ok(()) => code,
        Err(reason) => refused(&format!("{TOOL}: {reason}\n"), 1).max(code),
    }
}

fn compare(
    top: &Path,
    options: &Options,
    copied: Copied,
    mut differs: impl FnMut(String),
) -> Result<(), String> {
    let output = Path::new(&options.output);
    mkdir(output)?;
    let output = fs::canonicalize(output).map_err(|error| at(output, error))?;
    let home = std::env::var_os("QUINT_HOME").ok_or("QUINT_HOME is unset")?;
    let home = Path::new(&home);
    // `quint` and `jar` start in each text's directory, and Quint reads the variable itself. A name with no
    // `/` is looked for on `PATH`.
    if home.is_relative() {
        return Err("QUINT_HOME is no absolute path".into());
    }
    let quint = &options.quint;
    if quint.as_encoded_bytes().contains(&b'/') && Path::new(quint).is_relative() {
        return Err("--quint is a relative path".into());
    }
    let version = declared_version(top, "apalache").map_err(|error| error.to_string())?;
    let jar = home
        .join(format!("apalache-dist-{version}"))
        .join("apalache/lib/apalache.jar");
    let source = top.join("quint");
    for text in &TEXTS {
        let made = output.join(text.main);
        mkdir(&made)?;
        extended(&jar, &made, copied)?;
        compiled(&options.quint, &source, text, &made, copied)?;
        let module = format!("{}.tla", text.main);
        for name in [module.as_str()].iter().chain(&EXTENDED) {
            let held = top.join(text.directory).join(name);
            let made = made.join(name);
            if let Some(line) = differing(&read(&held)?, &read(&made)?) {
                differs(format!(
                    "{}/{name}: line {line} differs from the text made again, {}\n",
                    text.directory,
                    made.display()
                ));
            }
        }
    }
    Ok(())
}

/// `start` runs `program` in `made` with its standard output into the new file `printed`, and waits for it.
/// Each candidate of the search of `PATH` takes a copy of the file's descriptor, by `copied`: a copy that fails
/// ends the start ahead of the child, with the file's path.
fn start(
    program: &OsStr,
    args: &[OsString],
    made: &Path,
    printed: &Path,
    copied: Copied,
) -> Result<(), String> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(printed)
        .map_err(|error| at(printed, error))?;
    let environ: Environ = std::env::vars_os().collect();
    let named = |said: String| format!("{} {said}", program.display());
    let unstarted = |error: &dyn Display| named(format!("did not start: {error}"));
    process::refuse_ignored_sigchld().map_err(|error| unstarted(&error))?;
    let mut set = |command: &mut Command| {
        let copy = copied(&file);
        let copy = copy.map_err(|error| io::Error::new(error.kind(), at(printed, error)))?;
        command.args(args).current_dir(made).stdout(copy);
        Ok(())
    };
    let child = process::spawned(program, &environ, Overlong::Skipped, &mut set);
    let mut child = child.map_err(|error| unstarted(&error))?;
    let status = child
        .wait()
        .map_err(|error| named(format!("was not waited for: {error}")))?;
    match status.success() {
        true => Ok(()),
        false => Err(named(format!("ended with {status}"))),
    }
}

fn extended(jar: &Path, made: &Path, copied: Copied) -> Result<(), String> {
    let mut args: Vec<OsString> = vec!["--extract".into(), "--file".into(), jar.into()];
    args.extend(EXTENDED.map(|name| format!("{LIBRARY}/{name}").into()));
    start("jar".as_ref(), &args, made, &made.join("jar.txt"), copied)?;
    for name in EXTENDED {
        let taken = made.join(LIBRARY).join(name);
        let mut module = String::from_utf8(read(&taken)?).map_err(|error| at(&taken, error))?;
        if name == LINKED {
            let reason = "the module holds its line that links a code review not exactly once";
            module = quoted(&module).ok_or_else(|| at(&taken, reason))?;
        }
        write_new(&made.join(name), module.as_bytes(), false)?;
    }
    Ok(())
}

/// `module` with [`NAMING`] in the place of its one line that is [`LINKING`] and a number.
fn quoted(module: &str) -> Option<String> {
    let (ahead, behind) = module.split_once(LINKING)?;
    let (number, rest) = behind.split_once('\n')?;
    let whole = !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit());
    (whole && !rest.contains(LINKING)).then(|| [ahead, NAMING, rest].concat())
}

fn compiled(
    quint: &OsStr,
    source: &Path,
    text: &Text,
    made: &Path,
    copied: Copied,
) -> Result<(), String> {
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
    start(quint, &args, made, &printed, copied)?;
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
