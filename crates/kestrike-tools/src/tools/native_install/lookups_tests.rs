use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::{lacking, lookups};
use crate::environ::Environ;
use crate::paths::tests::Scratch;
use crate::tools::native_install::USAGE;

/// A stand-in program `name` of `directory`: a shell text at mode 0700.
fn program(directory: &Path, name: &str, text: &str) {
    let mut options = OpenOptions::new();
    let opened = options.write(true).create(true).truncate(true).mode(0o700);
    let mut file = opened.open(directory.join(name)).unwrap();
    file.write_all(format!("#!/bin/sh\n{text}").as_bytes())
        .unwrap();
}

/// A compiler that appends one line to `$LOG` for each start, its name, its words and the
/// text it read, and exits 1 where the text names `$NO_HEADER` or a word is `$NO_LINK`.
const COMPILER: &str = "text=$(cat)\n\
    printf '%s %s <%s\\n' \"${0##*/}\" \"$*\" \"$text\" >> \"$LOG\"\n\
    case $text in *\"<$NO_HEADER>\"*) exit 1 ;; esac\n\
    for word; do [ \"$word\" != \"$NO_LINK\" ] || exit 1; done\n\
    exit 0\n";

/// A `pkg-config` that appends its words to `$LOG` and knows every package but `$NO_PACKAGE`.
const PKG_CONFIG: &str = "printf 'pkg-config %s\\n' \"$*\" >> \"$LOG\"\n\
    [ \"$1\" = --exists ] && [ \"$2\" != \"$NO_PACKAGE\" ]\n";

fn names(names: &[&str]) -> Vec<OsString> {
    names.iter().map(OsString::from).collect()
}

/// The variables a probe starts under: a search path of `bin` and the system's directories of
/// `cat` and `sh`, the log, and `more`.
fn environ(bin: &Path, log: &Path, more: &[(&str, &str)]) -> Environ {
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let mut environ: Environ = vec![("PATH".into(), path.into()), ("LOG".into(), log.into())];
    environ.extend(more.iter().map(|(name, value)| (name.into(), value.into())));
    environ
}

/// The host of the install records: three headers, one library, one package.
fn asked(environ: &Environ, file: &Path) -> Vec<String> {
    lacking(
        environ,
        file.as_os_str(),
        &names(&["numaif.h", "execinfo.h", "linux/userfaultfd.h"]),
        &names(&["numa"]),
        &names(&["openssl"]),
    )
}

/// Each probe is one start with the words and the text of its kind, in the operands' order: a
/// header is preprocessed from `#include <NAME>` with the words of `CFLAGS`, the library is
/// linked into FILE from a program of no statement with the words of `CFLAGS` and `LDFLAGS`,
/// and the package is asked of `pkg-config --exists`. The lines are written out by hand. A word
/// that handed `LDFLAGS` to a header's probe, linked without the program's text or asked
/// `pkg-config` ahead of the compiler writes other lines.
#[test]
fn each_probe_starts_with_the_words_and_the_text_of_its_kind_in_the_operands_order() {
    let scratch = Scratch::new("lookups-words");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    program(&bin, "cc", COMPILER);
    program(&bin, "pkg-config", PKG_CONFIG);
    let file = scratch.0.join("probe");
    let flags = [
        ("CFLAGS", "-O1\t-g"),
        ("LDFLAGS", " -L/lib/one\n-L/lib/two "),
    ];
    assert_eq!(asked(&environ(&bin, &log, &flags), &file), [""; 0]);
    let expected = format!(
        "cc -O1 -g -E -x c - <#include <numaif.h>\n\
         cc -O1 -g -E -x c - <#include <execinfo.h>\n\
         cc -O1 -g -E -x c - <#include <linux/userfaultfd.h>\n\
         cc -O1 -g -L/lib/one -L/lib/two -x c -o {} - -lnuma <int main(void) {{ return 0; }}\n\
         pkg-config --exists openssl\n",
        file.display()
    );
    assert_eq!(fs::read_to_string(&log).unwrap(), expected);
}

/// A row of the case below: the variables that make a stand-in refuse, and what the host then
/// lacks.
type Row = (
    &'static [(&'static str, &'static str)],
    &'static [&'static str],
);

/// The word names what the host lacks by its kind, in the operands' order, and nothing else.
/// Each row's compiler refuses one header or the link, or its `pkg-config` knows no `openssl`.
/// A word that stopped at its first failed probe names one of the last row's four.
#[test]
fn a_failed_probe_is_named_by_its_kind_in_the_operands_order() {
    let scratch = Scratch::new("lookups-lacking");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    program(&bin, "cc", COMPILER);
    program(&bin, "pkg-config", PKG_CONFIG);
    let file = scratch.0.join("probe");
    #[rustfmt::skip]
    let rows: [Row; 5] = [
        (&[("NO_HEADER", "numaif.h")], &["the header numaif.h"]),
        (&[("NO_HEADER", "linux/userfaultfd.h")], &["the header linux/userfaultfd.h"]),
        (&[("NO_LINK", "-lnuma")], &["the library numa"]),
        (&[("NO_PACKAGE", "openssl")], &["the pkg-config metadata of openssl"]),
        (
            &[("NO_HEADER", "execinfo.h"), ("NO_LINK", "-lnuma"), ("NO_PACKAGE", "openssl")],
            &["the header execinfo.h", "the library numa", "the pkg-config metadata of openssl"],
        ),
    ];
    for (refusals, expected) in rows {
        let lacking = asked(&environ(&bin, &log, refusals), &file);
        assert_eq!(lacking, expected, "{refusals:?}");
    }
}

/// The compiler is the first word of `CC` with its further words ahead of the flags, and `cc`
/// where `CC` holds no word. A compiler that does not start lacks each header and the library,
/// and the package is still asked: a word that read a failed start as an answered probe lacks
/// nothing on a host with no compiler.
#[test]
fn the_compiler_is_the_first_word_of_cc_and_one_that_does_not_start_lacks_each_of_its_probes() {
    let scratch = Scratch::new("lookups-compiler");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    program(&bin, "own-cc", COMPILER);
    program(&bin, "pkg-config", PKG_CONFIG);
    let file = scratch.0.join("probe");
    let named = environ(
        &bin,
        &log,
        &[("CC", "own-cc --sysroot=/s"), ("CFLAGS", "-g")],
    );
    assert_eq!(asked(&named, &file), [""; 0]);
    let started = fs::read_to_string(&log).unwrap();
    let first = "own-cc --sysroot=/s -g -E -x c - <#include <numaif.h>\n";
    assert!(started.starts_with(first), "{started}");
    let compiler = [
        "the header numaif.h",
        "the header execinfo.h",
        "the header linux/userfaultfd.h",
        "the library numa",
    ];
    for value in [None, Some(""), Some(" \t"), Some("absent-cc -g")] {
        let set: &[(&str, &str)] = match value {
            Some(value) => &[("CC", value)],
            None => &[],
        };
        // `bin` holds no `cc`, and the search path's other directories are emptied for it.
        let mut environ = environ(&bin, &log, set);
        environ[0].1 = bin.clone().into();
        assert_eq!(asked(&environ, &file), compiler, "CC={value:?}");
    }
}

/// The operands part at `--libraries` and at `--packages` behind it; a call without either is
/// the usage at exit 2 and starts no probe.
#[test]
fn operands_without_the_two_marks_in_their_order_are_the_usage() {
    let file = OsStr::new("/nonexistent/probe");
    for operands in [
        &[][..],
        &["numaif.h"],
        &["--libraries", "numa"],
        &["--packages", "openssl", "--libraries", "numa"],
    ] {
        let stop = lookups(file, &names(operands)).expect_err("the usage");
        assert_eq!(
            (stop.code, stop.stdout.as_str(), stop.stderr.as_str()),
            (2, "", format!("{USAGE}\n").as_str()),
            "{operands:?}"
        );
    }
}
