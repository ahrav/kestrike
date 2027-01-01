use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::time::{Duration, Instant};

use super::{failed, lookups};
use crate::environ::Environ;
use crate::paths::tests::Scratch;
use crate::tools::native_install::USAGE;

/// The limit a case gives a probe that ends by itself: far above the time a stand-in or the
/// host's compiler takes, so no such probe meets it.
const WAIT: Duration = Duration::from_secs(60);

/// A stand-in program `name` of `directory`: a shell text at mode 0700, written by the crate's
/// writer process, so that no thread of this process holds the file open for writing when a
/// case starts it.
fn program(directory: &Path, name: &str, text: &str) {
    crate::stand_in::executable_private(&directory.join(name), &format!("#!/bin/sh\n{text}"));
}

/// A compiler that appends to `$LOG` for each start its name, each of its words between
/// brackets and the text it read, and exits 1 where the text names `$NO_HEADER` or a word is
/// `$NO_LINK`. The brackets show where one word ends and the next begins. It prints nothing on
/// standard error.
const COMPILER: &str = "text=$(cat)\n\
    { printf '%s' \"${0##*/}\"; printf ' [%s]' \"$@\"; printf ' <%s\\n' \"$text\"; } >> \"$LOG\"\n\
    case $text in *\"<$NO_HEADER>\"*) exit 1 ;; esac\n\
    for word; do [ \"$word\" != \"$NO_LINK\" ] || exit 1; done\n\
    exit 0\n";

/// A `pkg-config` that appends its words to `$LOG`, each between brackets, and knows every
/// package but `$NO_PACKAGE`. It prints nothing on standard error.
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
    failed(
        environ,
        file.as_os_str(),
        &names(&["numaif.h", "execinfo.h", "linux/userfaultfd.h"]),
        &names(&["numa"]),
        &names(&["openssl"]),
        WAIT,
    )
}

/// The probes of that host that failed, where each probe ran.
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

/// A row of the case below: the variables that make a stand-in refuse, and the probes that
/// then fail.
type Row = (
    &'static [(&'static str, &'static str)],
    &'static [&'static str],
);

/// The word names each failed probe by its kind, in the operands' order, with its program and
/// exit status behind it, and nothing else. Each row's compiler refuses one header or the link,
/// or its `pkg-config` knows no `openssl`; the stand-ins print nothing, and the entry says so.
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
        (&[("NO_HEADER", "numaif.h")], &["the header numaif.h (cc exited 1 and printed nothing)"]),
        (
            &[("NO_HEADER", "linux/userfaultfd.h")],
            &["the header linux/userfaultfd.h (cc exited 1 and printed nothing)"],
        ),
        (&[("NO_LINK", "-lnuma")], &["the library numa (cc exited 1 and printed nothing)"]),
        (
            &[("NO_PACKAGE", "openssl")],
            &["the pkg-config metadata of openssl (pkg-config exited 1 and printed nothing)"],
        ),
        (
            &[("NO_HEADER", "execinfo.h"), ("NO_LINK", "-lnuma"), ("NO_PACKAGE", "openssl")],
            &[
                "the header execinfo.h (cc exited 1 and printed nothing)",
                "the library numa (cc exited 1 and printed nothing)",
                "the pkg-config metadata of openssl (pkg-config exited 1 and printed nothing)",
            ],
        ),
    ];
    for (refusals, expected) in rows {
        let failed = asked(&environ(&bin, &log, refusals), &file);
        assert_eq!(failed, expected, "{refusals:?}");
    }
}

/// The four probes of the compiler as each fails under a compiler named `cc` that prints
/// nothing: the three headers and the library, in the operands' order.
const COMPILED: [&str; 4] = [
    "the header numaif.h (cc exited 1 and printed nothing)",
    "the header execinfo.h (cc exited 1 and printed nothing)",
    "the header linux/userfaultfd.h (cc exited 1 and printed nothing)",
    "the library numa (cc exited 1 and printed nothing)",
];

/// A compiler of a host that holds each header under `-I/only/here` and each library under
/// `-L/only/here` alone: a start exits 0 where one of its words is either and 1 where none is.
const ELSEWHERE: &str = "cat > /dev/null\n\
    for word; do case $word in -I/only/here | -L/only/here) exit 0 ;; esac; done\n\
    exit 1\n";

/// A header or a library that the host reaches through `CFLAGS` or `LDFLAGS` alone is one
/// whose probe fails: the configuration the probes stand for gets its compile and link
/// arguments from SPDK's own call and reads neither variable, so it does not find them either.
/// The same directories among the words of `CC`, which that configuration does get, answer each
/// probe. A word that took the words of the two variables back into its probes fails none in
/// the first run.
#[test]
fn the_probe_of_a_file_the_host_reaches_through_cflags_or_ldflags_alone_fails() {
    let scratch = Scratch::new("lookups-flags");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    program(&bin, "cc", ELSEWHERE);
    program(&bin, "pkg-config", PKG_CONFIG);
    let file = scratch.0.join("probe");
    let flags = [("CFLAGS", "-I/only/here"), ("LDFLAGS", "-L/only/here")];
    assert_eq!(asked(&environ(&bin, &log, &flags), &file), COMPILED);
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
/// as a failed probe. A word that read a failed start as a failed lookup tells the builder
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
/// the second exits 1 for each probe, and each header's probe and the library's fail. A word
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
    let refusing = environ(&bin, &log, &[("CC", "refusing-cc")]);
    assert_eq!(
        asked(&refusing, &file),
        COMPILED.map(|probe| probe.replace("(cc ", "(refusing-cc "))
    );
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
    let file = scratch.0.join("probe");
    let failed = failed(&environ, file.as_os_str(), &[header], &[], &[], WAIT);
    assert_eq!(
        failed.unwrap(),
        ["the header a\u{fffd}b.h (cc exited 1 and printed nothing)"]
    );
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
/// a header whose one line is an `#error` and counts it as held, and the probe of a header of
/// no file fails with the compiler's own words behind it. Each operand is the header's absolute
/// path under the scratch directory, so no word of `CC` holds that path: a path with a blank
/// in it would part there. A word that preprocessed an inclusion of the header fails the first
/// probe as well, where the configuration writes its line.
#[test]
fn a_header_that_is_found_is_held_whatever_its_text_does_and_the_probe_of_one_of_no_file_fails() {
    let scratch = Scratch::new("lookups-presence");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    let include = scratch.0.join("include");
    fs::create_dir(&include).unwrap();
    let (stops, absent) = (include.join("stops.h"), include.join("of-no-file.h"));
    fs::write(&stops, "#error this header stops a compile\n").unwrap();
    let environ = environ(&bin, &log, &[]);
    let headers = [stops.into_os_string(), absent.clone().into_os_string()];
    let file = scratch.0.join("probe");
    let failed = failed(&environ, file.as_os_str(), &headers, &[], &[], WAIT).unwrap();
    let opening = format!("the header {} (cc exited 1: ", absent.display());
    assert!(
        matches!(failed.as_slice(), [one] if one.starts_with(&opening) && one.contains("could not be found")),
        "{failed:?}"
    );
}

/// A failed probe carries what its program printed, and no more of it than the word keeps. The
/// stand-in linker exits 1 with a first line that names the output it could not write and 600
/// further bytes: the entry holds that line and the bytes behind it up to the 512th of the
/// stream, on one line, the line feed between them as a space. A word that sent a probe's
/// words nowhere reports a host that holds libnuma, and whose scratch directory is gone or
/// full, as a host without libnuma; one that kept the stream whole prints all of it.
///
/// The host's own compiler then links against the C library, which every host that compiles
/// holds, into a FILE whose directory does not stand: that probe fails too, and its entry
/// holds the linker's words on the output, which name the directory.
#[test]
fn a_failed_probe_carries_the_first_bytes_of_what_its_program_printed() {
    const FIRST: &str = "ld: cannot open output file: No such file or directory";
    let scratch = Scratch::new("lookups-printed");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    let wordy =
        format!("cat > /dev/null\necho '{FIRST}' >&2\nprintf '%0600d\\n' 0 | tr 0 x >&2\nexit 1\n");
    program(&bin, "wordy-cc", &wordy);
    let file = scratch.0.join("probe");
    let stand_in = environ(&bin, &log, &[("CC", "wordy-cc")]);
    let failed_under = |environ: &Environ, file: &Path, library: &str| {
        failed(
            environ,
            file.as_os_str(),
            &[],
            &names(&[library]),
            &[],
            WAIT,
        )
        .unwrap()
    };
    // The first line and its line feed are 55 bytes of the 512 the word keeps.
    assert_eq!(FIRST.len(), 54);
    let kept = format!(
        "the library numa (wordy-cc exited 1: {FIRST} {})",
        "x".repeat(512 - 55)
    );
    assert_eq!(failed_under(&stand_in, &file, "numa"), [kept]);
    let gone = scratch.0.join("gone").join("probe");
    let host = environ(&bin, &log, &[]);
    let unwritten = failed_under(&host, &gone, "c");
    let opening = "the library c (cc exited 1: ";
    assert!(
        matches!(unwritten.as_slice(), [one] if one.starts_with(opening) && one.contains("gone")),
        "{unwritten:?}"
    );
}

/// A probe that runs past its limit has answered nothing: the word ends it, reaps it and stops
/// with a sentence that names the program and the limit. The stand-in compiler writes its
/// process id and sleeps for thirty seconds without a read of its standard input; the second
/// row's header is 1,300 bytes long, so its probe's text fills most of the smallest pipe, and
/// the word's write of it returns all the same. Each row ends within half the stand-in's
/// sleep, and the process of that id is gone when the word returns. A word that waited for the
/// probe's exit returns behind the sleep with a probe that passed.
#[test]
fn a_probe_that_runs_past_its_limit_is_ended_and_has_answered_nothing() {
    let limit = Duration::from_secs(1);
    let scratch = Scratch::new("lookups-limit");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    program(&bin, "cc", "echo $$ > \"$LOG\"\nexec sleep 30\n");
    let file = scratch.0.join("probe");
    let environ = environ(&bin, &log, &[]);
    for header in ["numaif.h".to_owned(), "a".repeat(1300)] {
        let began = Instant::now();
        let headers = names(&[header.as_str()]);
        let stopped = failed(&environ, file.as_os_str(), &headers, &[], &[], limit)
            .expect_err("a probe that sleeps past its limit");
        assert_eq!(
            stopped,
            "the probe cc ran past its limit of 1s and was ended"
        );
        assert!(
            began.elapsed() < Duration::from_secs(15),
            "{:?}",
            began.elapsed()
        );
        let id = fs::read_to_string(&log).unwrap();
        let entry = Path::new("/proc").join(id.trim());
        assert!(!entry.exists(), "the probe {} runs on", id.trim());
    }
}

/// The operands part at `--libraries` and at `--packages` behind it; a call without either is
/// the usage at exit 2 and starts no probe. So is a call with an operand that no probe can
/// carry: a header that holds `>`, `"`, a line feed or a carriage return, each of which ends
/// the name inside the probe's text, since the preprocessor reads a bare carriage return as
/// the end of a line; a header of 1,400 bytes, whose probe's text is longer than the 4,096
/// bytes the smallest pipe holds; and a package that opens with `-`, which `pkg-config` reads
/// as an option. A word that handed such an operand on answers for another header, as for
/// `a` where it was asked for `a` and `b.h` on two lines, waits on a probe that does not read,
/// or takes `pkg-config --exists --version` at exit 0 for a package the host holds.
#[test]
fn operands_without_the_two_marks_in_their_order_or_that_no_probe_can_carry_are_the_usage() {
    let file = OsStr::new("/nonexistent/probe");
    let long = "a".repeat(1400);
    for operands in [
        &[][..],
        &["numaif.h"],
        &["--libraries", "numa"],
        &["--packages", "openssl", "--libraries", "numa"],
        &["numaif.h>", "--libraries", "--packages"],
        &["a\"b.h", "--libraries", "--packages"],
        &["numaif.h\n#include <other.h", "--libraries", "--packages"],
        &["a\rb.h", "--libraries", "--packages"],
        &[long.as_str(), "--libraries", "--packages"],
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
