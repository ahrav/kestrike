//! `lookups FILE [HEADER ...] --libraries [LIBRARY ...] --packages [PACKAGE ...]` asks the build
//! host for each development file its operands name and prints each probe that failed.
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
//! input and `pkg-config` reads nothing there.
//!
//! A probe asks the host for its operand byte for byte: a HEADER's bytes stand in the probe's
//! text as they were given, and the printed name alone is the lossy form of one that is no
//! UTF-8. An operand that no probe can carry is the usage at exit 2, ahead of the first probe:
//! a HEADER that holds `>`, `"`, a line feed or a carriage return, each of which ends the name
//! inside the probe's text, since the preprocessor reads a carriage return as the end of a line
//! as well; a HEADER whose probe's text is longer than [`TEXT`] bytes; and a PACKAGE whose
//! first byte is `-`, which `pkg-config` reads as an option.
//!
//! No probe holds the word. The word writes a probe's text in one write, and a text of at most
//! [`TEXT`] bytes fits the smallest buffer Linux gives a pipe, so the write returns whether or
//! not the probe reads. Each probe then runs under [`LIMIT`] in the crate's bounded capture,
//! [`kept_within`]: its standard output goes nowhere, its standard error is read to its end,
//! and the word keeps the first [`KEPT_BYTES`] bytes of it. At the limit the capture ends the
//! probe's program with SIGKILL and reaps it; a process that program started and left behind
//! is not the word's child.
//!
//! The word prints nothing and exits 0 where each probe exits 0. Where a probe exits
//! otherwise, the word prints each failed probe in the operands' order, parted by `; ` and
//! with no line feed, and exits 1 with nothing on standard error. A failed probe is named by
//! its kind, `the header NAME`, `the library NAME` or `the pkg-config metadata of NAME`, with
//! the program, its exit status and what it printed on standard error behind it in
//! parentheses. A failed probe is not yet a file the host lacks: a link that cannot write FILE
//! exits as a link that finds no library does, and the program's own words tell the two apart.
//! A probe that does not start, whose end cannot be read, that a signal ends or that runs past
//! [`LIMIT`] has answered nothing: the word stops at it with exit 1, nothing on standard output
//! and one line on standard error that names the program and the cause, which `build` reads as
//! probes that did not run.

use std::env;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::process::Stdio;
use std::time::Duration;

use super::cleared::KEPT;
use super::command::USAGE;
use crate::environ::{Environ, get};
use crate::process::{Interrupt, Overlong, kept_within, refuse_ignored_sigchld, spawned};
use crate::tools::json_field::document::Stop;

/// The operand that opens the libraries.
const LIBRARIES: &str = "--libraries";
/// The operand that opens the packages.
const PACKAGES: &str = "--packages";
/// The program a link probe compiles.
const PROGRAM: &[u8] = b"int main(void) { return 0; }\n";
/// The longest run of one probe. A preprocessing, a link of one empty program and a query of
/// `pkg-config` each end within a second on a host that builds the pinned SPDK.
const LIMIT: Duration = Duration::from_secs(60);
/// The most bytes of a probe's text: one page of the smallest size Linux has, which the
/// buffer of every pipe holds whole.
const TEXT: usize = 4096;
/// The most bytes the word keeps of what a failed probe printed on standard error.
const KEPT_BYTES: usize = 512;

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

/// What a failed probe printed on standard error, as the word shows it behind the probe's exit
/// status: the kept bytes on one line, each control character as a space and the blanks at
/// either end cut, or the words that it printed nothing.
fn printed(stderr: &[u8]) -> String {
    let shown = |letter: char| if letter.is_control() { ' ' } else { letter };
    let line: String = String::from_utf8_lossy(stderr).chars().map(shown).collect();
    match line.trim() {
        "" => " and printed nothing".to_owned(),
        line => format!(": {line}"),
    }
}

/// What the probe `program`, started with `arguments` under exactly the variables of `environ`,
/// failed with, or `None` where it exits 0: the program, its exit status and what it printed on
/// standard error, as [`printed`] shows the first [`KEPT_BYTES`] bytes of it. With a `text`, of
/// [`TEXT`] bytes at the most, the program reads it on standard input; one that ends without
/// reading it leaves a closed pipe, and its exit status alone counts. The probe runs under
/// `limit`, and at the limit the capture ends it and reaps it.
///
/// # Errors
///
/// `probed` returns the sentence of a probe that answered nothing: one that does not start,
/// whose end cannot be read, that runs past `limit`, or that a signal ends.
fn probed(
    environ: &Environ,
    program: &OsStr,
    arguments: &[OsString],
    text: Option<&[u8]>,
    limit: Duration,
) -> Result<Option<String>, String> {
    let input = || match text {
        Some(_) => Stdio::piped(),
        None => Stdio::null(),
    };
    let named = program.to_string_lossy();
    let started = spawned(program, environ, Overlong::Skipped, &mut |command| {
        command.args(arguments).stdin(input());
        command.stdout(Stdio::null()).stderr(Stdio::piped());
        Ok(())
    });
    let mut child =
        started.map_err(|error| format!("the probe {named} does not start: {error}"))?;
    if let (Some(mut pipe), Some(text)) = (child.stdin.take(), text) {
        // The pipe's buffer holds the whole text, so the write returns with the probe's read or
        // without it, and the pipe closes behind it.
        let _ = pipe.write_all(text);
    }
    // The tool installs no handler that records a signal, so the capture's record stays empty
    // and the first error below does not arise.
    let kept = kept_within(child, limit, KEPT_BYTES, &Interrupt::new())
        .map_err(|stop| format!("signal {} ended the wait for the probe {named}", stop.0))?
        .map_err(|error| format!("the end of the probe {named} cannot be read: {error}"))?;
    let Some((output, _)) = kept else {
        return Err(format!(
            "the probe {named} ran past its limit of {limit:?} and was ended"
        ));
    };
    match output.status.code() {
        Some(0) => Ok(None),
        Some(code) => Ok(Some(format!(
            "{named} exited {code}{}",
            printed(&output.stderr)
        ))),
        None => Err(format!(
            "the probe {named} ended otherwise than by an exit: {}",
            output.status
        )),
    }
}

/// The probes of `headers`, `libraries` and `packages` that fail on a host that starts its
/// programs under `environ`, in that order, each by its kind and name with what [`probed`]
/// gives for it in parentheses. A link writes its program to `file`, and each probe runs under
/// `limit`.
///
/// # Errors
///
/// `failed` returns the sentence of the first probe that answered nothing, as [`probed`]
/// gives it.
pub(crate) fn failed(
    environ: &Environ,
    file: &OsStr,
    headers: &[OsString],
    libraries: &[OsString],
    packages: &[OsString],
    limit: Duration,
) -> Result<Vec<String>, String> {
    let mut compiler = parted(environ, "CC");
    if compiler.is_empty() {
        compiler.push("cc".into());
    }
    let compiled = |more: &[&[OsString]], text: &[u8]| {
        let mut arguments = compiler[1..].to_vec();
        arguments.extend(more.iter().flat_map(|words| words.iter().cloned()));
        probed(environ, &compiler[0], &arguments, Some(text), limit)
    };
    let words = |words: &[&str]| -> Vec<OsString> { words.iter().map(OsString::from).collect() };
    let mut failed = Vec::new();
    let preprocess = words(&["-E", "-x", "c", "-"]);
    for header in headers {
        if let Some(why) = compiled(&[&preprocess], &presence(header.as_bytes()))? {
            failed.push(format!("the header {} ({why})", header.to_string_lossy()));
        }
    }
    for library in libraries {
        let mut named = OsString::from("-l");
        named.push(library);
        let output = [OsString::from("-x"), "c".into(), "-o".into(), file.into()];
        if let Some(why) = compiled(&[&output, &words(&["-"]), &[named]], PROGRAM)? {
            failed.push(format!("the library {} ({why})", library.to_string_lossy()));
        }
    }
    for package in packages {
        let asked = [OsString::from("--exists"), package.clone()];
        if let Some(why) = probed(environ, OsStr::new("pkg-config"), &asked, None, limit)? {
            let package = package.to_string_lossy();
            failed.push(format!("the pkg-config metadata of {package} ({why})"));
        }
    }
    Ok(failed)
}

/// Whether a probe can carry each of `headers` and `packages` as it was given. A header's name
/// stands in the probe's text between quotes and between `<` and `>` on one line, so one that
/// holds `>`, `"`, a line feed or a carriage return, which the preprocessor reads as the end
/// of a line as well, asks for another file; a header whose probe's text is longer than
/// [`TEXT`] bytes is one that a probe could leave unread with the word's write of it waiting;
/// and `pkg-config` takes a word that opens with `-` as an option and answers for no package.
fn carried(headers: &[OsString], packages: &[OsString]) -> bool {
    let ends = |byte: &u8| matches!(byte, b'>' | b'"' | b'\n' | b'\r');
    let cut = |header: &OsString| {
        let name = header.as_bytes();
        name.iter().any(ends) || presence(name).len() > TEXT
    };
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
/// probe that answered nothing, and exit 1 with the failed probes on standard output where one
/// fails.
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
    let failed =
        failed(&environ, file, headers, libraries, packages, LIMIT).map_err(Stop::refused)?;
    if failed.is_empty() {
        return Ok(String::new());
    }
    Err(Stop::exit(1, "").after(failed.join("; ")))
}

#[cfg(test)]
#[path = "lookups_tests.rs"]
mod tests;
