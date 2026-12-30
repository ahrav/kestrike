//! The check judges a linked binary by its ELF symbol table alone. A pass covers the function and
//! untyped symbols that the table defines: inlined code has no row of its own there, and the check
//! skips the rows of every other type, objects and thread-local storage among them.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::NAME;
use super::mangled;
use super::table::{Row, defined};
use crate::scan_barriers::{EM_AARCH64, sections};
use crate::stream::{catch_file_size_signal, emit};

const EM_X86_64: u16 = 62;
const BINARY_LIMIT: u64 = 1 << 30;

const USAGE: &str = "usage: measure-symbols BINARY; on the measurement road this tool stands behind \
                     measure-composed and ahead of kestrike-measure: docs/agents/tools.md, section \
                     The measurement road.";

const INTERCEPTORS: [&str; 3] = ["bcmp", "memcmp", "__sanitizer_weak_hook_memcmp"];
const CRATES: [&str; 2] = ["kestrike", "kestrike_measure"];
const KEPT: [&[&str]; 2] = [
    &["storage", "device", "spdk", "hardware_tests"],
    &["storage", "volume", "warm", "cycle_tests"],
];

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        return said(&format!("SIGXFSZ cannot be caught: {error}"));
    }
    // A help word is no BINARY: `-h` or `--help` as the one word prints the usage on standard
    // output, and the tool opens no file of that name. A file so named is written `./-h`.
    let binary = match args {
        [word] if word == "-h" || word == "--help" => {
            return match emit(io::stdout().as_fd(), &format!("{USAGE}\n")) {
                Ok(()) => 0,
                Err(error) => said(&format!("standard output: {error}")),
            };
        }
        [word] => word,
        _ => return said(USAGE),
    };
    match checked(Path::new(binary)) {
        Ok((text, passed)) => match emit(io::stdout().as_fd(), &text) {
            Ok(()) => u8::from(!passed),
            Err(error) => said(&format!("standard output: {error}")),
        },
        Err(why) => said(&why),
    }
}

pub(super) fn checked(path: &Path) -> Result<(String, bool), String> {
    let shown = path.display();
    let image = read(path).map_err(|why| format!("{shown}: {why}"))?;
    let headers = sections(&image, &[EM_AARCH64, EM_X86_64])
        .map_err(|refusal| format!("{shown}: {refusal}"))?;
    let rows = defined(&image, &headers).map_err(|why| format!("{shown}: {why}"))?;
    let digest = crate::python::hexdigest(&image);
    let refused = judged(&rows);
    if refused.is_empty() {
        return Ok((format!("{digest}  passed\n"), true));
    }
    let line = |(name, why): &(&str, &str)| digest.len() + name.len() + why.len() + 13;
    let length = (refused.iter()).fold(0usize, |sum, refusal| sum.saturating_add(line(refusal)));
    if length > image.len() {
        return Err(format!(
            "{shown}: the refusals hold more bytes than the file"
        ));
    }
    let mut text = String::with_capacity(length);
    for (name, why) in &refused {
        text.push_str(&format!("{digest}  refused {name}: {why}\n"));
    }
    Ok((text, false))
}

fn said(why: &str) -> u8 {
    let _ = emit(io::stderr().as_fd(), &format!("{NAME}: {why}\n"));
    2
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| error.to_string())?;
    let meta = file.metadata().map_err(|error| error.to_string())?;
    if !meta.is_file() {
        return Err("not a regular file".to_owned());
    }
    let mut image = Vec::new();
    let taken = file.take(BINARY_LIMIT + 1).read_to_end(&mut image);
    taken.map_err(|error| error.to_string())?;
    if image.len() as u64 > BINARY_LIMIT {
        return Err(format!("larger than {BINARY_LIMIT} bytes"));
    }
    Ok(image)
}

pub(super) fn judged<'r>(rows: &'r [Row]) -> Vec<(&'r str, &'static str)> {
    let mut refused: Vec<(&str, &str)> = (rows.iter())
        .filter_map(|row| refusal(row.name()).map(|why| (row.name(), why)))
        .collect();
    let placed = || rows.iter().filter(|row| row.placed());
    if !placed().any(|row| row.name() == "main") {
        refused.push(("main", "the table defines no function main"));
    }
    let of_crate = |row: &&Row| {
        rust(row.name())
            .and_then(mangled::paths)
            .is_some_and(|paths| CRATES.contains(&paths[0].crate_name.as_str()))
    };
    if !placed().any(|row| of_crate(&row)) {
        refused.push(("kestrike", "the table defines no function of the crate"));
    } else if !placed().any(|row| row.local() && of_crate(&row)) {
        let why = "the table defines no local function of the crate";
        refused.push(("kestrike", why));
    }
    refused
}

fn rust(name: &str) -> Option<&str> {
    if name.starts_with("_R") {
        return Some(name);
    }
    if !name.starts_with("_ZN") {
        return None;
    }
    let ends = (name.match_indices('.').map(|(at, _)| at)).chain([name.len()]);
    (ends.rev())
        .find(|&end| hashed(&name.as_bytes()[..end]))
        .map(|end| &name[..end])
}

fn hashed(core: &[u8]) -> bool {
    let Some(head) = core.strip_suffix(b"E") else {
        return false;
    };
    let Some(hash) = head.len().checked_sub(19).map(|at| &head[at..]) else {
        return false;
    };
    hash.starts_with(b"17h") && hash[3..].iter().all(u8::is_ascii_hexdigit)
}

fn fuzzer(name: &str) -> bool {
    scope(name.as_bytes()).is_some_and(|rest| rest.starts_with(b"6fuzzer"))
}

fn scope(name: &[u8]) -> Option<&[u8]> {
    let mut rest = name.strip_prefix(b"_Z")?;
    loop {
        rest = match rest {
            [b'Z', tail @ ..] => tail,
            [b'T', b'H' | b'W', tail @ ..] => tail,
            [b'T', b'h' | b'v', ..] => call_offset(&rest[1..])?,
            [b'T', b'c', tail @ ..] => call_offset(call_offset(tail)?)?,
            _ => break,
        };
    }
    let rest = rest.strip_prefix(b"N")?;
    let mut at = 0;
    while at < rest.len() && matches!(rest[at], b'r' | b'V' | b'K') {
        at += 1;
    }
    let rest = &rest[at..];
    Some(
        rest.strip_prefix(b"R")
            .or(rest.strip_prefix(b"O"))
            .unwrap_or(rest),
    )
}

fn call_offset(rest: &[u8]) -> Option<&[u8]> {
    let (mut rest, numbers) = match rest {
        [b'h', tail @ ..] => (tail, 1),
        [b'v', tail @ ..] => (tail, 2),
        _ => return None,
    };
    for _ in 0..numbers {
        rest = rest.strip_prefix(b"n").unwrap_or(rest);
        let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
        if digits == 0 {
            return None;
        }
        rest = rest[digits..].strip_prefix(b"_")?;
    }
    Some(rest)
}

fn refusal(name: &str) -> Option<&'static str> {
    if INTERCEPTORS.contains(&name) || name.starts_with("LLVMFuzzer") {
        return Some("libFuzzer's interceptor");
    }
    if fuzzer(name) {
        return Some("libFuzzer's namespace fuzzer");
    }
    let name = rust(name)?;
    let Some(paths) = mangled::paths(name) else {
        return Some("a Rust name the check cannot read");
    };
    if paths.iter().any(|path| path.crate_name == "test") {
        return Some("libtest's crate test");
    }
    if paths.iter().any(|path| path.crate_name == "libfuzzer_sys") {
        return Some("the crate libfuzzer_sys");
    }
    (paths.iter())
        .any(|path| {
            CRATES.contains(&path.crate_name.as_str())
                && through_tests(&path.crate_name, &path.segments)
        })
        .then_some("a path through a test module")
}

/// The checker exempts a `tests` or `*_tests` module in `kestrike` when its path from the crate root
/// matches a `KEPT` entry through modules alone.
fn through_tests(crate_name: &str, segments: &[(char, String)]) -> bool {
    (0..segments.len()).any(|at| {
        let (namespace, name) = &segments[at];
        let tested = name == "tests" || name.ends_with("_tests");
        let kept = crate_name == "kestrike"
            && KEPT.iter().any(|kept| {
                kept.len() == at + 1
                    && (segments[..=at].iter().zip(kept.iter()))
                        .all(|((space, segment), module)| *space == 't' && segment == module)
            });
        *namespace == 't' && tested && !kept
    })
}
