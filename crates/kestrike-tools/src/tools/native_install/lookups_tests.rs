use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;

use super::{lacking, lookups};
use crate::environ::Environ;
use crate::paths::tests::Scratch;
use crate::tools::native_install::USAGE;

/// A stand-in program `name` of `directory`: a shell text at mode 0700, written by the crate's
/// writer process, so that no thread of this process holds the file open for writing when a
/// case starts it.
fn program(directory: &Path, name: &str, text: &str) {
    crate::stand_in::executable_private(&directory.join(name), &format!("#!/bin/sh\n{text}"));
}

/// A compiler that appends to `$LOG` for each start its name, each of its words between
/// brackets and the text it read, and exits 1 where the text names `$NO_HEADER` or a word is
/// `$NO_LINK`. The brackets show where one word ends and the next begins.
const COMPILER: &str = "text=$(cat)\n\
    { printf '%s' \"${0##*/}\"; printf ' [%s]' \"$@\"; printf ' <%s\\n' \"$text\"; } >> \"$LOG\"\n\
    case $text in *\"<$NO_HEADER>\"*) exit 1 ;; esac\n\
    for word; do [ \"$word\" != \"$NO_LINK\" ] || exit 1; done\n\
    exit 0\n";

/// A `pkg-config` that appends its words to `$LOG`, each between brackets, and knows every
/// package but `$NO_PACKAGE`.
const PKG_CONFIG: &str = "{ printf 'pkg-config'; printf ' [%s]' \"$@\"; echo; } >> \"$LOG\"\n\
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
fn answered(environ: &Environ, file: &Path) -> Result<Vec<String>, String> {
    lacking(
        environ,
        file.as_os_str(),
        &names(&["numaif.h", "execinfo.h", "linux/userfaultfd.h"]),
        &names(&["numa"]),
        &names(&["openssl"]),
    )
}

/// What that host lacks where each probe ran.
fn asked(environ: &Environ, file: &Path) -> Vec<String> {
    answered(environ, file).expect("each probe ran")
}

/// The text of a header's probe, written out by hand as Meson 0.63's `has_header` sends it for
/// a header of no prefix.
fn presence(name: &str) -> String {
    format!(
        "#ifdef __has_include\n #if !__has_include(\"{name}\")\n  #error \"Header '{name}' could \
         not be found\"\n #endif\n#else\n #include <{name}>\n#endif"
    )
}

/// Each probe is one start with the words and the text of its kind, in the operands' order: a
/// header is preprocessed from the presence test of `cc.has_header`, the library is linked into
/// FILE from a program of no statement, and the package is asked of `pkg-config --exists`. No probe takes a word of
/// `CFLAGS` or of `LDFLAGS`, which the case sets. The lines are written out by hand, each word
/// between its own brackets. A word that handed either variable to a probe, passed the four
/// words of a header's probe as one, linked without the program's text or asked `pkg-config`
/// ahead of the compiler writes other lines.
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
        "cc [-E] [-x] [c] [-] <{}\n\
         cc [-E] [-x] [c] [-] <{}\n\
         cc [-E] [-x] [c] [-] <{}\n\
         cc [-x] [c] [-o] [{}] [-] [-lnuma] <int main(void) {{ return 0; }}\n\
         pkg-config [--exists] [openssl]\n",
        presence("numaif.h"),
        presence("execinfo.h"),
        presence("linux/userfaultfd.h"),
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
/// A word that stopped at its first failed probe names one of the last row's three.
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

/// A compiler of a host that holds each header under `-I/only/here` and each library under
/// `-L/only/here` alone: a start exits 0 where one of its words is either and 1 where none is.
const ELSEWHERE: &str = "cat > /dev/null\n\
    for word; do case $word in -I/only/here | -L/only/here) exit 0 ;; esac; done\n\
    exit 1\n";

/// A header or a library that the host reaches through `CFLAGS` or `LDFLAGS` alone is one the
/// host lacks: the configuration the probes stand for gets its compile and link arguments from
/// SPDK's own call and reads neither variable, so it does not find them either. The same
/// directories among the words of `CC`, which that configuration does get, answer each probe. A
/// word that took the words of the two variables back into its probes lacks nothing in the
/// first run.
#[test]
fn a_file_the_host_reaches_through_cflags_or_ldflags_alone_is_one_it_lacks() {
    let scratch = Scratch::new("lookups-flags");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    program(&bin, "cc", ELSEWHERE);
    program(&bin, "pkg-config", PKG_CONFIG);
    let file = scratch.0.join("probe");
    let flags = [("CFLAGS", "-I/only/here"), ("LDFLAGS", "-L/only/here")];
    let compiler = [
        "the header numaif.h",
        "the header execinfo.h",
        "the header linux/userfaultfd.h",
        "the library numa",
    ];
    assert_eq!(asked(&environ(&bin, &log, &flags), &file), compiler);
    let words = [("CC", "cc -I/only/here -L/only/here")];
    assert_eq!(asked(&environ(&bin, &log, &words), &file), [""; 0]);
}

/// The compiler is the first word of `CC` with its further words ahead of the probe's own, and
/// `cc` where `CC` holds no word. A `CC` of a wrapper and a compiler starts the wrapper with
/// the compiler as its first word and each further word as a word of its own, in that order,
/// as the pinned build's own first call of `$CC` does: a probe that passed `CC` as one word
/// starts no program of that name, and one that passed the further words as one logs one pair
/// of brackets for them. A compiler that does not start has answered nothing: the
/// word stops at its first probe with a sentence that names the program, and names no header
/// as one the host lacks. A word that read a failed start as a failed lookup tells the builder
/// of a host with no compiler to install four development files.
#[test]
fn the_compiler_is_the_first_word_of_cc_and_one_that_does_not_start_has_answered_nothing() {
    let scratch = Scratch::new("lookups-compiler");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    program(&bin, "wrapper", COMPILER);
    program(&bin, "pkg-config", PKG_CONFIG);
    let file = scratch.0.join("probe");
    let named = environ(&bin, &log, &[("CC", "wrapper own-cc\t--sysroot=/s")]);
    assert_eq!(asked(&named, &file), [""; 0]);
    let started = fs::read_to_string(&log).unwrap();
    let first = format!(
        "wrapper [own-cc] [--sysroot=/s] [-E] [-x] [c] [-] <{}\n",
        presence("numaif.h")
    );
    assert!(started.starts_with(&first), "{started}");
    for (value, program) in [
        (None, "cc"),
        (Some(""), "cc"),
        (Some(" \t"), "cc"),
        (Some("absent-cc -g"), "absent-cc"),
    ] {
        let set: &[(&str, &str)] = match value {
            Some(value) => &[("CC", value)],
            None => &[],
        };
        // `bin` holds no `cc`, and the search path's other directories are emptied for it.
        let mut environ = environ(&bin, &log, set);
        environ[0].1 = bin.clone().into();
        let stopped = answered(&environ, &file).expect_err("no compiler starts");
        let opening = format!("the probe {program} does not start: ");
        assert!(stopped.starts_with(&opening), "CC={value:?}: {stopped}");
    }
}

/// A probe that a signal ends has answered nothing either, and one that exits 1 has answered:
/// the first compiler ends itself by SIGKILL, and the word stops with a sentence that names it;
/// the second exits 1 for each probe, and the host lacks each header and the library. A word
/// that read every end but exit 0 as a failed lookup names four files for the first compiler.
#[test]
fn a_probe_that_a_signal_ends_has_answered_nothing_and_one_that_exits_1_has_answered() {
    let scratch = Scratch::new("lookups-signal");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    program(&bin, "cc", "kill -KILL $$\n");
    program(&bin, "refusing-cc", "exit 1\n");
    program(&bin, "pkg-config", PKG_CONFIG);
    let file = scratch.0.join("probe");
    let stopped = answered(&environ(&bin, &log, &[]), &file).expect_err("a killed probe");
    let opening = "the probe cc ended otherwise than by an exit: ";
    assert!(stopped.starts_with(opening), "{stopped}");
    let compiler = [
        "the header numaif.h",
        "the header execinfo.h",
        "the header linux/userfaultfd.h",
        "the library numa",
    ];
    let refusing = environ(&bin, &log, &[("CC", "refusing-cc")]);
    assert_eq!(asked(&refusing, &file), compiler);
}

/// A header's bytes reach the compiler as they were given, and the printed name alone is the
/// lossy form. The name holds the byte 0xff, which is no UTF-8: a word that built the probe's
/// text from the lossy name asks the compiler for a name with U+FFFD in that place, the three
/// bytes 0xef 0xbf 0xbd, which is another file.
#[test]
fn a_header_s_bytes_reach_the_compiler_as_given_and_the_printed_name_is_the_lossy_form() {
    let scratch = Scratch::new("lookups-bytes");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    program(&bin, "cc", "cat >> \"$LOG\"\nexit 1\n");
    let header = OsString::from_vec(b"a\xffb.h".to_vec());
    let environ = environ(&bin, &log, &[]);
    let lacking = lacking(
        &environ,
        OsStr::new("/nonexistent/probe"),
        &[header],
        &[],
        &[],
    );
    assert_eq!(lacking.unwrap(), ["the header a\u{fffd}b.h"]);
    let text = fs::read(&log).unwrap();
    for form in [&b"(\"a\xffb.h\")"[..], b"'a\xffb.h'", b"<a\xffb.h>"] {
        let held = text.windows(form.len()).any(|window| window == form);
        assert!(held, "{:?}", String::from_utf8_lossy(&text));
    }
    assert!(
        !text
            .windows(3)
            .any(|window| window == "\u{fffd}".as_bytes())
    );
}

/// A header's probe tells whether the header is present and reads none of its contents, as
/// `cc.has_header` does with a compiler that defines `__has_include`: the host's compiler finds
/// a header whose one line is an `#error` and counts it as held, and it lacks a header of no
/// file. The directory stands among the words of `CC`. A word that preprocessed an inclusion of
/// the header lacks the first one as well, where the configuration writes its line.
#[test]
fn a_header_that_is_found_is_held_whatever_its_text_does_and_one_of_no_file_is_lacked() {
    let scratch = Scratch::new("lookups-presence");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    let include = scratch.0.join("include");
    fs::create_dir(&include).unwrap();
    fs::write(
        include.join("stops.h"),
        "#error this header stops a compile\n",
    )
    .unwrap();
    let compiler = format!("cc -I{}", include.display());
    let environ = environ(&bin, &log, &[("CC", compiler.as_str())]);
    let headers = names(&["stops.h", "of-no-file.h"]);
    let lacking = lacking(
        &environ,
        OsStr::new("/nonexistent/probe"),
        &headers,
        &[],
        &[],
    );
    assert_eq!(lacking.unwrap(), ["the header of-no-file.h"]);
}

/// The operands part at `--libraries` and at `--packages` behind it; a call without either is
/// the usage at exit 2 and starts no probe. So is a call with an operand that no probe can
/// carry: a header that holds `>`, `"` or a line feed, which ends the name inside the probe's
/// text, and a package that opens with `-`, which `pkg-config` reads as an option. A word that
/// handed such an operand on answers for another header, or takes `pkg-config --exists
/// --version` at exit 0 for a package the host holds.
#[test]
fn operands_without_the_two_marks_in_their_order_or_that_no_probe_can_carry_are_the_usage() {
    let file = OsStr::new("/nonexistent/probe");
    for operands in [
        &[][..],
        &["numaif.h"],
        &["--libraries", "numa"],
        &["--packages", "openssl", "--libraries", "numa"],
        &["numaif.h>", "--libraries", "--packages"],
        &["a\"b.h", "--libraries", "--packages"],
        &["numaif.h\n#include <other.h", "--libraries", "--packages"],
        &["--libraries", "--packages", "--version"],
        &["--libraries", "--packages", "openssl", "-x"],
    ] {
        let stop = lookups(file, &names(operands)).expect_err("the usage");
        assert_eq!(
            (stop.code, stop.stdout.as_str(), stop.stderr.as_str()),
            (2, "", format!("{USAGE}\n").as_str()),
            "{operands:?}"
        );
    }
}
