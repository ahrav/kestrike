//! `lookups FILE [HEADER ...] --libraries [LIBRARY ...] --packages [PACKAGE ...]` asks the build
//! host for each development file its operands name and prints what the host lacks.
//!
//! `crates/spdk-sys/native/install.sh build` starts the word ahead of its clone with the lookups
//! of the pinned DPDK's configuration that the host of each install record answers with "found",
//! rows H1 to H3 of the script's head comment. One probe stands for each operand:
//!
//! - a HEADER: the compiler preprocesses the text of Meson's `cc.has_header`, which asks
//!   `__has_include("HEADER")` where the compiler defines that operator and includes
//!   `<HEADER>` where it does not. With the operator the probe tells whether the header is
//!   present and reads none of its contents, so a header that is found counts as held whatever
//!   its own text does, as the configuration counts it;
//! - a LIBRARY: the compiler links a program of no statement with `-lLIBRARY` into FILE, as
//!   `cc.find_library` does. FILE is an output: the link writes it in the place of a file that
//!   stands under that name, so a caller names a path of a scratch directory;
//! - a PACKAGE: `pkg-config --exists PACKAGE`.
//!
//! Each probe starts under the variables of [`KEPT`] alone, as the word `cleared` starts
//! `configure`. The compiler is the first word of `CC`, or `cc` where `CC` is unset or holds no
//! word, and the further words of `CC` follow it. The value's words are parted at spaces, tabs
//! and line feeds and no quoting is read: the pinned build's own first calls of the compiler
//! expand `$CC` unquoted, `scripts/detect_cc.sh` at line 87 to read the compiler's kind
//! (`$CC -v`) and `configure` at line 183 to read its machine (`$CC -dumpmachine`), so a probe
//! starts the compiler on the words those calls get. A `CC` that needs a quoted blank is not
//! served: that build fails at its first step whatever a probe does. A probe takes no word of
//! `CFLAGS` or of `LDFLAGS`: the probes stand for the lookups of the bundled DPDK's
//! configuration, which SPDK's `dpdkbuild/Makefile` starts at line 229 with `CC` and with
//! compile and link arguments of its own (`-Dc_args`, `-Dc_link_args`), so that configuration
//! reads neither variable, and a header or a library that the host reaches through one of them
//! alone is one the configuration does not find. The compiler reads a probe's text on standard
//! input, `pkg-config` reads nothing there, and what a probe prints goes nowhere.
//!
//! A probe asks the host for its operand byte for byte: a HEADER's bytes stand in the probe's
//! text as they were given, and the printed name alone is the lossy form of one that is no
//! UTF-8. An operand that no probe can carry is the usage at exit 2, ahead of the first probe:
//! a HEADER that holds `>`, `"` or a line feed, which ends the name inside the probe's text, and
//! a PACKAGE whose first byte is `-`, which `pkg-config` reads as an option.
//!
//! The word prints nothing and exits 0 where each probe exits 0. Where a probe exits otherwise,
//! the word prints what the host lacks in the operands' order, `the header NAME`,
//! `the library NAME` or `the pkg-config metadata of NAME`, parted by `, ` and with no line
//! feed, and exits 1 with nothing on standard error. A probe that does not start, whose end
//! cannot be read or that a signal ends has answered nothing: the word stops at it with exit 1,
//! nothing on standard output and one line on standard error that names the program and the
//! cause, which `build` reads as probes that did not run.

use std::env;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::process::Stdio;

use super::cleared::KEPT;
use super::command::USAGE;
use crate::environ::{Environ, get};
use crate::process::{Overlong, refuse_ignored_sigchld, spawned};
use crate::tools::json_field::document::Stop;

/// The operand that opens the libraries.
const LIBRARIES: &str = "--libraries";
/// The operand that opens the packages.
const PACKAGES: &str = "--packages";
/// The program a link probe compiles.
const PROGRAM: &[u8] = b"int main(void) { return 0; }\n";

/// The text of the probe of `header`, as Meson's `cc.has_header` writes it for a header of no
/// prefix: a presence test where the compiler defines `__has_include`, and the header's
/// inclusion where it does not.
fn presence(header: &[u8]) -> Vec<u8> {
    [
        b"#ifdef __has_include\n #if !__has_include(\"".as_slice(),
        header,
        b"\")\n  #error \"Header '",
        header,
        b"' could not be found\"\n #endif\n#else\n #include <",
        header,
        b">\n#endif\n",
    ]
    .concat()
}

/// The words of the variable `name` of `environ`, parted at spaces, tabs and line feeds.
fn parted(environ: &Environ, name: &str) -> Vec<OsString> {
    let value = get(environ, name).map(OsString::as_os_str);
    let blank = |byte: &u8| matches!(byte, b' ' | b'\t' | b'\n');
    let words = value.unwrap_or_default().as_bytes().split(blank);
    let word = |word: &[u8]| OsStr::from_bytes(word).to_os_string();
    words.filter(|word| !word.is_empty()).map(word).collect()
}

/// Whether `program`, started with `arguments` under exactly the variables of `environ`, exits
/// 0. With a `text`, the program reads it on standard input; one that ends without reading it
/// leaves a closed pipe, and its exit status alone counts.
///
/// # Errors
///
/// `passes` returns the sentence of a probe that answered nothing: one that does not start,
/// whose end cannot be read, or that a signal ends.
fn passes(
    environ: &Environ,
    program: &OsStr,
    arguments: &[OsString],
    text: Option<&[u8]>,
) -> Result<bool, String> {
    let input = || match text {
        Some(_) => Stdio::piped(),
        None => Stdio::null(),
    };
    let named = program.to_string_lossy();
    let started = spawned(program, environ, Overlong::Skipped, &mut |command| {
        command.args(arguments).stdin(input());
        command.stdout(Stdio::null()).stderr(Stdio::null());
        Ok(())
    });
    let mut child =
        started.map_err(|error| format!("the probe {named} does not start: {error}"))?;
    if let (Some(mut pipe), Some(text)) = (child.stdin.take(), text) {
        let _ = pipe.write_all(text);
    }
    let unread = |error| format!("the end of the probe {named} cannot be read: {error}");
    let status = child.wait().map_err(unread)?;
    match status.code() {
        Some(code) => Ok(code == 0),
        None => Err(format!(
            "the probe {named} ended otherwise than by an exit: {status}"
        )),
    }
}

/// What a host that starts its programs under `environ` lacks of `headers`, `libraries` and
/// `packages`, in that order. A link writes its program to `file`.
///
/// # Errors
///
/// `lacking` returns the sentence of the first probe that answered nothing, as [`passes`]
/// gives it.
pub(crate) fn lacking(
    environ: &Environ,
    file: &OsStr,
    headers: &[OsString],
    libraries: &[OsString],
    packages: &[OsString],
) -> Result<Vec<String>, String> {
    let mut compiler = parted(environ, "CC");
    if compiler.is_empty() {
        compiler.push("cc".into());
    }
    let compiled = |more: &[&[OsString]], text: &[u8]| {
        let mut arguments = compiler[1..].to_vec();
        arguments.extend(more.iter().flat_map(|words| words.iter().cloned()));
        passes(environ, &compiler[0], &arguments, Some(text))
    };
    let words = |words: &[&str]| -> Vec<OsString> { words.iter().map(OsString::from).collect() };
    let mut lacking = Vec::new();
    let preprocess = words(&["-E", "-x", "c", "-"]);
    for header in headers {
        if !compiled(&[&preprocess], &presence(header.as_bytes()))? {
            lacking.push(format!("the header {}", header.to_string_lossy()));
        }
    }
    for library in libraries {
        let mut named = OsString::from("-l");
        named.push(library);
        let output = [OsString::from("-x"), "c".into(), "-o".into(), file.into()];
        if !compiled(&[&output, &words(&["-"]), &[named]], PROGRAM)? {
            lacking.push(format!("the library {}", library.to_string_lossy()));
        }
    }
    for package in packages {
        let asked = [OsString::from("--exists"), package.clone()];
        if !passes(environ, OsStr::new("pkg-config"), &asked, None)? {
            let package = package.to_string_lossy();
            lacking.push(format!("the pkg-config metadata of {package}"));
        }
    }
    Ok(lacking)
}

/// Whether a probe can carry each of `headers` and `packages` as it was given. A header's name
/// stands in the probe's text between quotes and between `<` and `>` on one line, so one that
/// holds `>`, `"` or a line feed asks for another file, and `pkg-config` takes a word that opens with `-` as an option
/// and answers for no package.
fn carried(headers: &[OsString], packages: &[OsString]) -> bool {
    let ends = |byte: &u8| matches!(byte, b'>' | b'"' | b'\n');
    let cut = |header: &OsString| header.as_bytes().iter().any(ends);
    let option = |package: &OsString| package.as_bytes().first() == Some(&b'-');
    !headers.iter().any(cut) && !packages.iter().any(option)
}

/// `lookups` answers the word for FILE and the operands behind it.
///
/// # Errors
///
/// `lookups` returns `Stop::exit(2, USAGE)` for operands without `--libraries` or without
/// `--packages` behind it and for an operand that no probe can carry, a refusal where SIGCHLD
/// is ignored, since the status of no probe could be read, a refusal with the sentence of a
/// probe that answered nothing, and exit 1 with the names on standard output where the host
/// lacks one.
pub fn lookups(file: &OsStr, operands: &[OsString]) -> Result<String, Stop> {
    let usage = || Stop::exit(2, USAGE);
    let at = |mark: &str, words: &[OsString]| words.iter().position(|word| word == mark);
    let libraries = at(LIBRARIES, operands).ok_or_else(usage)?;
    let (headers, rest) = (&operands[..libraries], &operands[libraries + 1..]);
    let packages = at(PACKAGES, rest).ok_or_else(usage)?;
    let (libraries, packages) = (&rest[..packages], &rest[packages + 1..]);
    if !carried(headers, packages) {
        return Err(usage());
    }
    refuse_ignored_sigchld().map_err(Stop::refused)?;
    let kept = |name: &&str| env::var_os(name).map(|value| (OsString::from(name), value));
    let environ: Environ = KEPT.iter().filter_map(kept).collect();
    let lacking = lacking(&environ, file, headers, libraries, packages).map_err(Stop::refused)?;
    if lacking.is_empty() {
        return Ok(String::new());
    }
    Err(Stop::exit(1, "").after(lacking.join(", ")))
}

#[cfg(test)]
#[path = "lookups_tests.rs"]
mod tests;
