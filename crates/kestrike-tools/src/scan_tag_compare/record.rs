//! Recording reads one executable, resolves each declared site to its one function symbol inside
//! one executable `PROGBITS` section, and records the disassembler's listing of that extent. The
//! demangler reads every function name on its standard input; the disassembler and the version
//! query take the caller's standard input. Each child starts in `environ` and its streams read as
//! UTF-8 with `\r\n` and a lone `\r` taken as `\n`.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::Path;
use std::process::{Output, Stdio};
use std::sync::LazyLock;

use regex::Regex;

use super::run::{Site, fault, os_error, refusal};
use super::{EM_X86_64, MACHINES};
use crate::classes::compiled;
use crate::environ::Environ;
use crate::git;
use crate::json::{Integer, Object, Value};
use crate::python::{self, hexdigest, repr_3_9 as repr};
use crate::scan_barriers::{
    Class, EM_AARCH64, End as Stop, SHF_EXECINSTR, SHT_PROGBITS, functions, hex, sections,
};
use crate::text::{Text, newlines, text};

static SUFFIXES: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"( \(\.llvm\.{}+\))+\z|::h[0-9a-f]{{16}}\z",
        python::DIGIT.as_str()
    ))
});

fn started(environ: &Environ, words: &[OsString], input: Option<&[u8]>) -> io::Result<Output> {
    let (program, args) = words.split_first().expect("a command names its program");
    let child = git::spawned(environ, program, |command| {
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if input.is_some() {
            command.stdin(Stdio::piped());
        }
        Ok(())
    })?;
    match input {
        Some(bytes) => git::fed(child, bytes),
        None => git::collected(child),
    }
}

fn start_failed(error: &io::Error, program: &OsStr) -> String {
    os_error(error, Path::new(program))
}

fn decoded(bytes: Vec<u8>, stream: &str) -> Result<String, Stop> {
    String::from_utf8(bytes)
        .map(newlines)
        .map_err(|error| refusal(format!("the {stream} holds no UTF-8: {error}")))
}

fn listed(words: &[OsString]) -> Value {
    Value::Array(
        words
            .iter()
            .map(|word| Value::String(Text::from_os(word)))
            .collect(),
    )
}

fn empty_command() -> Stop {
    fault(Class::ValueError, "an empty command names no program")
}

pub(super) fn demangle(
    names: &[&str],
    demangler: &[OsString],
    environ: &Environ,
) -> Result<Vec<String>, Stop> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    if demangler.is_empty() {
        return Err(empty_command());
    }
    let shown = repr(&listed(demangler));
    let failed = |sentence: String| refusal(format!("the demangler {shown} failed: {sentence}"));
    let input = format!("{}\n", names.join("\n"));
    let output = started(environ, demangler, Some(input.as_bytes()))
        .map_err(|error| failed(start_failed(&error, &demangler[0])))?;
    let status = output.status;
    let stdout = decoded(output.stdout, "demangler's standard output")?;
    decoded(output.stderr, "demangler's standard error")?;
    if !status.success() {
        let ending = match status.code() {
            Some(code) => format!("returned non-zero exit status {code}."),
            None => format!("died with signal {}.", -python::returncode(status)),
        };
        return Err(failed(format!("Command '{shown}' {ending}")));
    }
    let lines = Text::from(stdout.as_str()).splitlines();
    if lines.len() != names.len() {
        return Err(refusal(format!(
            "the demangler returned {} names for {}",
            lines.len(),
            names.len()
        )));
    }
    Ok(lines
        .iter()
        .map(|line| {
            SUFFIXES
                .replace_all(line.to_str().expect("a decoded line"), "")
                .into_owned()
        })
        .collect())
}

pub(super) fn tool_version(command: &[OsString], environ: &Environ) -> Result<Value, Stop> {
    let program = command.first().ok_or_else(empty_command)?;
    let words = [program.clone(), OsString::from("--version")];
    let Ok(output) = started(environ, &words, None) else {
        return Ok(Value::Null);
    };
    let stdout = decoded(output.stdout, "version query's standard output")?;
    let stderr = decoded(output.stderr, "version query's standard error")?;
    let shown = if stdout.is_empty() { stderr } else { stdout };
    Ok(Value::Array(
        Text::from(shown.as_str())
            .strip()
            .splitlines()
            .into_iter()
            .take(2)
            .map(Value::String)
            .collect(),
    ))
}

fn disassembled(
    objdump: &[OsString],
    executable: &OsStr,
    x86: bool,
    start: u128,
    stop: u128,
    environ: &Environ,
) -> Result<String, Stop> {
    let mut words = objdump.to_vec();
    words.extend(["-d", "-z", "-C", "--no-show-raw-insn"].map(OsString::from));
    if x86 {
        words.push("--x86-asm-syntax=intel".into());
    }
    words.push(format!("--start-address={start:#x}").into());
    words.push(format!("--stop-address={stop:#x}").into());
    words.push(executable.to_owned());
    let output = started(environ, &words, None)
        .map_err(|error| refusal(start_failed(&error, &objdump[0])))?;
    let stdout = decoded(output.stdout, "disassembler's standard output")?;
    let stderr = decoded(output.stderr, "disassembler's standard error")?;
    if !output.status.success() {
        let shown: String = Text::from(stderr.as_str())
            .strip()
            .to_str()
            .expect("a decoded stream")
            .chars()
            .take(200)
            .collect();
        return Err(refusal(format!(
            "the disassembler exited {}: {shown}",
            python::returncode(output.status)
        )));
    }
    Ok(stdout)
}

pub(super) fn record_extents(
    executable: &OsStr,
    sites: &[Site],
    objdump: &[OsString],
    demangler: &[OsString],
    environ: &Environ,
) -> Result<Value, Stop> {
    let read = super::run::pure(Path::new(executable));
    let image = fs::read(&read).map_err(|error| refusal(os_error(&error, &read)))?;
    let headers = sections(&image, &[EM_X86_64, EM_AARCH64])?;
    let number = u16::from_le_bytes([image[18], image[19]]);
    let machine = MACHINES
        .iter()
        .find(|(known, _)| *known == number)
        .map(|(_, name)| *name)
        .expect("sections admits the two machines alone");
    let symbols = functions(&image, &headers)?;
    let mangled: Vec<&str> = symbols.iter().map(|symbol| symbol.name()).collect();
    let names = demangle(&mangled, demangler, environ)?;
    let mut command = Object::new();
    command.insert("command", listed(objdump));
    command.insert("version", tool_version(objdump, environ)?);
    let mut recorded = Object::new();
    for site in sites {
        let matches: Vec<_> = names
            .iter()
            .zip(&symbols)
            .filter(|(name, _)| site.symbol == name.as_str())
            .map(|(_, symbol)| symbol)
            .collect();
        let mut entry = Object::new();
        let [symbol] = matches.as_slice() else {
            entry.insert(
                "refused",
                Value::String(text!(
                    matches.len(),
                    " function symbols named ",
                    site.symbol
                )),
            );
            recorded.insert(site.site.clone(), Value::Object(entry));
            continue;
        };
        let (value, size) = (u128::from(symbol.value()), u128::from(symbol.size()));
        let index = usize::from(symbol.shndx());
        let section = (0 < index && index < headers.len()).then(|| &headers[index]);
        let inside = section.is_some_and(|section| {
            let (start, length) = (u128::from(section.addr()), u128::from(section.size()));
            section.kind() == SHT_PROGBITS
                && section.flags() & SHF_EXECINSTR != 0
                && start <= value
                && value < value + size
                && value + size <= start + length
        });
        if size == 0 || !inside {
            entry.insert(
                "refused",
                Value::String("an extent outside one executable PROGBITS section".into()),
            );
            recorded.insert(site.site.clone(), Value::Object(entry));
            continue;
        }
        let listing = disassembled(
            objdump,
            executable,
            machine == "x86-64",
            value,
            value + size,
            environ,
        )?;
        entry.insert("address", Value::String(hex(value as i128).into()));
        entry.insert("size", Value::Integer(Integer::from(symbol.size())));
        entry.insert("disassembly", Value::String(listing.into()));
        recorded.insert(site.site.clone(), Value::Object(entry));
    }
    let mut extents = Object::new();
    extents.insert("machine", Value::String(machine.into()));
    extents.insert("sha256", Value::String(hexdigest(&image).into()));
    extents.insert("objdump", Value::Object(command));
    extents.insert("sites", Value::Object(recorded));
    Ok(Value::Object(extents))
}
