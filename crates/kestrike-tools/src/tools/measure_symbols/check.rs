use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::NAME;
use super::mangled;
use crate::scan_barriers::{EM_AARCH64, Function, functions, sections};
use crate::stream::{catch_file_size_signal, emit};

const EM_X86_64: u16 = 62;
const BINARY_LIMIT: u64 = 1 << 30;

const INTERCEPTORS: [&str; 3] = ["bcmp", "memcmp", "__sanitizer_weak_hook_memcmp"];
const CRATES: [&str; 2] = ["kestrike", "kestrike_measure"];
const KEPT: [(&str, &str); 2] = [("spdk", "hardware_tests"), ("warm", "cycle_tests")];

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        return said(&format!("SIGXFSZ cannot be caught: {error}"));
    }
    let [binary] = args else {
        return said("usage: measure-symbols BINARY");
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
    let table = sections(&image, &[EM_AARCH64, EM_X86_64])
        .and_then(|headers| functions(&image, &headers))
        .map_err(|refusal| format!("{shown}: {refusal}"))?;
    let digest = crate::python::hexdigest(&image);
    let refused = judged(&table);
    let text: String = match refused.is_empty() {
        true => format!("{digest}  passed\n"),
        false => (refused.iter())
            .map(|line| format!("{digest}  refused {line}\n"))
            .collect(),
    };
    Ok((text, refused.is_empty()))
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

pub(super) fn judged(table: &[Function]) -> Vec<String> {
    let defined: Vec<&Function> = (table.iter())
        .filter(|function| function.shndx() != 0)
        .collect();
    let mut refused: Vec<String> = (defined.iter())
        .filter_map(|function| {
            let name = function.name();
            refusal(name).map(|why| format!("{name}: {why}"))
        })
        .collect();
    if !defined.iter().any(|function| function.name() == "main") {
        refused.push("main: the table defines no function main".to_owned());
    }
    let crate_defined = defined.iter().any(|function| {
        rust(function.name())
            .and_then(mangled::paths)
            .is_some_and(|paths| CRATES.contains(&paths[0].crate_name.as_str()))
    });
    if !crate_defined {
        refused.push("kestrike: the table defines no function of the crate".to_owned());
    }
    refused
}

fn rust(name: &str) -> Option<&str> {
    let hashed = |rest: &str| {
        let hash = rest.strip_suffix('E')?.rsplit_once("17h")?.1;
        (hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(())
    };
    match name.strip_prefix("_ZN") {
        Some(rest) => hashed(rest).map(|()| name),
        None => name.starts_with("_R").then_some(name),
    }
}

fn refusal(name: &str) -> Option<&'static str> {
    if INTERCEPTORS.contains(&name) || name.starts_with("LLVMFuzzer") {
        return Some("libFuzzer's interceptor");
    }
    if name.starts_with("_ZN6fuzzer") || name.starts_with("_ZNK6fuzzer") {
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
        .any(|path| CRATES.contains(&path.crate_name.as_str()) && through_tests(&path.segments))
        .then_some("a path through a test module")
}

fn through_tests(segments: &[(char, String)]) -> bool {
    (0..segments.len()).any(|at| {
        let (namespace, name) = &segments[at];
        let tested = name == "tests" || name.ends_with("_tests");
        let parent = at
            .checked_sub(1)
            .map_or("", |above| segments[above].1.as_str());
        *namespace == 't' && tested && !KEPT.contains(&(parent, name.as_str()))
    })
}
