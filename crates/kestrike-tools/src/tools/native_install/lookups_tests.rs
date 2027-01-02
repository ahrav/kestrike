use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{LIMIT, REAP, behind, failed, judged, lookups, stoppable};
use crate::environ::Environ;
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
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

/// The failed probes of the operands on a host that starts its programs under `environ`, each
/// probe under `limit` and with no signal recorded.
fn unsignalled(
    environ: &Environ,
    file: &OsStr,
    headers: &[OsString],
    libraries: &[OsString],
    packages: &[OsString],
    limit: Duration,
) -> Result<Vec<String>, String> {
    let none = Interrupt::new();
    failed(environ, file, headers, libraries, packages, limit, &none)
}

/// The host of the install records: three headers, one library, one package.
fn answered(environ: &Environ, file: &Path) -> Result<Vec<String>, String> {
    unsignalled(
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
    let failed = unsignalled(&environ, file.as_os_str(), &[header], &[], &[], WAIT);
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
    let failed = unsignalled(&environ, file.as_os_str(), &headers, &[], &[], WAIT).unwrap();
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
/// A second stand-in prints 600 spaces and then a line of text: its entry says that the 512
/// kept bytes hold no visible character, where a word that read blank kept bytes as an empty
/// stream says that a linker which named its cause printed nothing.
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
        unsignalled(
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
    let blank = "cat > /dev/null\nprintf '%600s' '' >&2\necho 'ld: no room' >&2\nexit 1\n";
    program(&bin, "blank-cc", blank);
    let blanks = environ(&bin, &log, &[("CC", "blank-cc")]);
    assert_eq!(
        failed_under(&blanks, &file, "numa"),
        [
            "the library numa (blank-cc exited 1 and printed no visible character in its first 512 \
          bytes)"
        ]
    );
    let gone = scratch.0.join("gone").join("probe");
    let host = environ(&bin, &log, &[]);
    let unwritten = failed_under(&host, &gone, "c");
    let opening = "the library c (cc exited 1: ";
    assert!(
        matches!(unwritten.as_slice(), [one] if one.starts_with(opening) && one.contains("gone")),
        "{unwritten:?}"
    );
}

/// What `/proc` shows of a process.
#[derive(Debug, PartialEq, Eq)]
enum Seen {
    /// No entry: the process has ended and was reaped.
    Absent,
    /// An entry in the state of a process that has ended and waits for its reap.
    Ended,
    /// An entry in another state.
    Running,
}

/// What `/proc` shows of the process `id`, by its state file. A state file that is not there
/// is absence, and so is the kernel's answer for a process that went while the file was read;
/// every other failed read, and a file of no state, fails the calling case and is no absence.
fn seen(id: &str) -> Seen {
    let file = Path::new("/proc").join(id).join("stat");
    match fs::read_to_string(&file) {
        Ok(stat) => {
            let behind = stat.rsplit(')').next().unwrap_or_default();
            match behind.trim_start().chars().next() {
                Some('Z' | 'X') => Seen::Ended,
                Some(_) => Seen::Running,
                None => panic!("{} holds no state: {stat:?}", file.display()),
            }
        }
        Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH)) => {
            Seen::Absent
        }
        Err(error) => panic!("{}: {error}", file.display()),
    }
}

/// The two ids of the line that a stand-in writes into `log` behind its start: its own and its
/// helper's. `None` where the file is not there or holds no whole line: the shell makes the
/// file and then writes the line with its line feed in one write, so such a file is of a
/// stand-in that has not reached its write, or that was ended ahead of it.
fn written(log: &Path) -> Option<(String, String)> {
    let line = match fs::read_to_string(log) {
        Ok(line) => line,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => panic!("{}: {error}", log.display()),
    };
    if !line.ends_with('\n') {
        return None;
    }
    let ids: Vec<&str> = line.split_whitespace().collect();
    let [program, helper] = ids[..] else {
        panic!("the stand-in wrote its id and its helper's: {ids:?}");
    };
    Some((program.to_owned(), helper.to_owned()))
}

/// Fails where the word left a process of the probe whose two ids `log` holds, parted by a
/// blank: the probe's program and the helper it started. The program is the word's own child,
/// and the word reaps it: its entry is absent when the word has returned, with no wait. The
/// helper is reaped by whichever process it falls to, so its entry may show an ended process
/// a while; the case fails where it still runs ten seconds on. A caller reads [`written`]
/// first where the word can end the stand-in ahead of its line: a log of no line fails here.
fn none_runs(log: &Path) {
    let Some((program, helper)) = written(log) else {
        panic!("the stand-in wrote no line into {}", log.display());
    };
    assert_eq!(
        seen(&program),
        Seen::Absent,
        "the word did not reap the probe's program {program}"
    );
    let began = Instant::now();
    while seen(&helper) == Seen::Running {
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "the probe's helper {helper} runs on"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A compiler that starts a helper, writes its own process id and the helper's to `$LOG` and
/// waits for the helper, which sleeps for two minutes: a wrapper that waits on the compiler
/// it started. It reads nothing of its standard input. The helper's sleep is far longer than
/// any time a case of this file gives the word and its own watch of the helper together, so a
/// helper that no longer runs was ended and did not end by itself.
const WAITING: &str = "sleep 120 &\necho \"$$ $!\" > \"$LOG\"\nwait\n";

/// A probe that runs past its limit has answered nothing: the word ends the probe's process
/// group, reaps its program and stops with a sentence that names the program and the limit.
/// The stand-in compiler is [`WAITING`]; the second
/// row's header is 1,300 bytes long, so its probe's text fills most of the smallest pipe, and
/// the word's write of it returns all the same. Each run ends no earlier than its limit and
/// within that limit, the word's bound on its reap and four seconds, and neither the stand-in
/// nor its helper runs when the word has returned. A word that
/// waited for the probe's exit returns behind the sleep with a probe that passed, one that
/// ended the probe's program alone leaves the helper it waited on running, and one that
/// stopped a probe ahead of its limit returns inside it.
///
/// The stand-in writes its line behind its start, and on a loaded host a limit of one second
/// can end it ahead of that line: such a run holds no id to judge by and shows nothing of the
/// word's stop. The row then runs again with a log of its own under twice the limit, up to
/// eight seconds, and the case judges the first run whose stand-in has written its line. A
/// log for each run keeps the line of an earlier run out of a later one's verdict. The bound
/// on a run's end is fifteen seconds for the first run and twenty-two for the last: with the
/// ten seconds in which `none_runs` watches a helper, far inside the helper's sleep of two
/// minutes, so a helper that does not run behind a run was ended by the word.
#[test]
fn a_probe_that_runs_past_its_limit_is_ended_with_its_group_and_has_answered_nothing() {
    let scratch = Scratch::new("lookups-limit");
    let bin = scratch.0.join("bin");
    fs::create_dir(&bin).unwrap();
    program(&bin, "cc", WAITING);
    let file = scratch.0.join("probe");
    for (row, header) in ["numaif.h".to_owned(), "a".repeat(1300)].iter().enumerate() {
        let headers = names(&[header.as_str()]);
        let mut limit = Duration::from_secs(1);
        let log = loop {
            let log = scratch.0.join(format!("log-{row}-{}", limit.as_secs()));
            let environ = environ(&bin, &log, &[]);
            let began = Instant::now();
            let stopped = unsignalled(&environ, file.as_os_str(), &headers, &[], &[], limit)
                .expect_err("a probe that sleeps past its limit");
            let waited = began.elapsed();
            assert_eq!(
                stopped,
                format!(
                    "the probe cc ran past its limit of {limit:?} and its process group was ended"
                )
            );
            assert!(
                waited >= limit,
                "the word stopped the probe {waited:?} into its limit of {limit:?}"
            );
            assert!(
                waited < limit + REAP + Duration::from_secs(4),
                "{waited:?} under a limit of {limit:?}"
            );
            if written(&log).is_some() {
                break log;
            }
            limit *= 2;
            assert!(
                limit <= Duration::from_secs(8),
                "the stand-in of row {row} wrote no line inside a limit of eight seconds"
            );
        };
        none_runs(&log);
    }
}

/// A probe that exits leaves no process of its group behind either: the stand-in compiler
/// starts a helper that sleeps for thirty seconds with the probe's standard error open, writes
/// both ids and exits at once, with 0 in the first row and with 1 in the second. The first
/// probe passes and the second fails with nothing printed, each within half the helper's
/// sleep, and the helper does not run when the word has returned. A word that stopped a
/// probe's group at the limit alone leaves the helper running behind each row, and waits
/// through the helper's sleep for the end of the stream the helper holds in the second.
#[test]
fn a_probe_that_exits_leaves_no_process_of_its_group_behind() {
    let scratch = Scratch::new("lookups-left");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    let leaving = |code: u8| format!("sleep 30 &\necho \"$$ $!\" > \"$LOG\"\nexit {code}\n");
    program(&bin, "passing-cc", &leaving(0));
    program(&bin, "failing-cc", &leaving(1));
    let file = scratch.0.join("probe");
    for (compiler, entries) in [
        ("passing-cc", &[][..]),
        (
            "failing-cc",
            &["the header numaif.h (failing-cc exited 1 and printed nothing)"][..],
        ),
    ] {
        let environ = environ(&bin, &log, &[("CC", compiler)]);
        let began = Instant::now();
        let failed = unsignalled(
            &environ,
            file.as_os_str(),
            &names(&["numaif.h"]),
            &[],
            &[],
            WAIT,
        );
        assert_eq!(failed.expect("the probe answers"), entries, "{compiler}");
        assert!(
            began.elapsed() < Duration::from_secs(15),
            "{compiler}: {:?}",
            began.elapsed()
        );
        none_runs(&log);
    }
}

/// An exit that the word sees behind the limit is no answer, whatever its status. The first
/// part gives [`judged`] the readings of the clock by hand, for a probe that began under a
/// limit of one second and whose program exited 0: seen at the limit it answers with its
/// status, seen a nanosecond behind it or not seen at all it has run past its limit, and a
/// program that a signal ended inside the limit has ended otherwise than by an exit. A word
/// that took the status of each exit it saw counts the late probe as one that passed, and the
/// build goes on behind a probe past its limit. The second part is a probe whose program
/// closes its standard error at once and exits 0 three seconds on, under the same limit: the
/// end of its stream comes inside the limit and its exit does not, and the word stops there.
/// The word's own limit is one minute; each case of this file gives a probe its own.
#[test]
fn an_exit_seen_behind_the_limit_is_no_answer_whatever_its_status() {
    assert_eq!(LIMIT, Duration::from_secs(60));
    let limit = Duration::from_secs(1);
    let began = Instant::now();
    let passed = ExitStatus::from_raw(0);
    let past = "the probe cc ran past its limit of 1s and its process group was ended";
    let seen = |behind: Duration, status| judged("cc", limit, began, Some(began + behind), status);
    assert_eq!(seen(limit, passed), Ok(0));
    assert_eq!(seen(limit, ExitStatus::from_raw(1 << 8)), Ok(1));
    let late = limit + Duration::from_nanos(1);
    assert_eq!(seen(late, passed), Err(past.to_owned()));
    assert_eq!(
        judged("cc", limit, began, None, passed),
        Err(past.to_owned())
    );
    let killed = seen(Duration::ZERO, ExitStatus::from_raw(libc::SIGKILL));
    let opening = "the probe cc ended otherwise than by an exit: ";
    assert!(
        killed.as_ref().is_err_and(|why| why.starts_with(opening)),
        "{killed:?}"
    );
    let scratch = Scratch::new("lookups-late");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    program(&bin, "cc", "exec 2>&-\nsleep 3\nexit 0\n");
    let file = scratch.0.join("probe");
    let headers = names(&["numaif.h"]);
    let environ = environ(&bin, &log, &[]);
    let stopped = unsignalled(&environ, file.as_os_str(), &headers, &[], &[], limit);
    assert_eq!(stopped, Err(past.to_owned()));
}

/// The time the signal's case gives the stand-in for its line. With the fifteen seconds the
/// word has behind the record and the ten in which `none_runs` watches a helper, it ends far
/// inside the probe's limit of a minute and the helper's sleep of two: a word that waited for
/// either answers too late behind the record.
const READY: Duration = Duration::from_secs(20);

/// How the signal's case's wait for the stand-in's line ended.
#[derive(Debug)]
enum Line {
    /// The line stood, and the case recorded its signal at this reading of the clock.
    Stands(Instant),
    /// The word had answered and no line stood: its probe did not start, or ended without one.
    Answered,
    /// No line stood [`READY`] into the wait, and the word had not answered.
    RanOut,
}

/// A signal that the word records ends the wait for a probe and the probe's group with it: a
/// probe leads a session of its own, which a signal to the word's process group does not
/// reach.
///
/// With a signal recorded ahead of the call the word starts no probe. That row's search path
/// is an empty directory, where the compiler's name resolves to no program: the word answers
/// with the signal's sentence, and a word that went on to the start answers that the probe
/// does not start. A stand-in that runs would prove less: the word could start it and end it
/// ahead of its first line.
///
/// With SIGTERM recorded into the wait for [`WAITING`], under a limit of one minute, the word
/// stops with a sentence that names the signal and the program within fifteen seconds of the
/// record, and neither the stand-in nor its helper runs when it has returned. A word that
/// read the record at the limit alone answers behind those fifteen seconds, and one that left
/// the probe to the signal leaves both running. The case records its signal once the
/// stand-in has written its line, and only then: a signal ahead of the line ends a stand-in
/// whose ids the case never learns. The wait for the line ends in one of three ways, which
/// [`Line`] names; the case goes on where the line stands and fails with the other two by
/// name. The fifteen seconds count from the record, so the time the stand-in takes to its
/// line is none of them, and a word that answers with no line, as for a probe that does not
/// start, ends the wait at once.
#[test]
fn a_recorded_signal_ends_the_wait_and_the_probe_s_group() {
    let scratch = Scratch::new("lookups-signalled");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    let empty = scratch.0.join("empty");
    fs::create_dir(&bin).unwrap();
    fs::create_dir(&empty).unwrap();
    program(&bin, "cc", WAITING);
    let file = scratch.0.join("probe");
    let environ = environ(&bin, &log, &[]);
    let headers = names(&["numaif.h"]);
    let under = |environ: &Environ, interrupt: &Interrupt| {
        let file = file.as_os_str();
        failed(environ, file, &headers, &[], &[], WAIT, interrupt)
    };
    let stopped = Err("signal 15 ended the wait for the probe cc".to_owned());
    let mut nowhere = environ.clone();
    nowhere[0].1 = empty.into();
    let ahead = Interrupt::new();
    ahead.record(libc::SIGTERM);
    assert_eq!(under(&nowhere, &ahead), stopped);
    let during = Interrupt::new();
    let answered = AtomicBool::new(false);
    let began = Instant::now();
    let (answer, line) = std::thread::scope(|scope| {
        let record = scope.spawn(|| {
            loop {
                if written(&log).is_some() {
                    during.record(libc::SIGTERM);
                    return Line::Stands(Instant::now());
                }
                if answered.load(Ordering::Acquire) {
                    return Line::Answered;
                }
                if began.elapsed() >= READY {
                    return Line::RanOut;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let answer = under(&environ, &during);
        answered.store(true, Ordering::Release);
        (answer, record.join().expect("the recording thread ends"))
    });
    let Line::Stands(recorded) = line else {
        panic!(
            "no signal was recorded behind a line of the stand-in ({line:?}); the word answered {answer:?}"
        );
    };
    let behind = recorded.elapsed();
    assert_eq!(answer, stopped);
    assert!(behind < Duration::from_secs(15), "{behind:?}");
    none_runs(&log);
}

/// The word asks once, ahead of its first probe, whether this host lets it end a probe's
/// process group, and starts no probe where the question refuses. With a question that
/// refuses, the answer is the refusal and the stand-in compiler has written no log; with one
/// that passes, each probe of the records' host runs and writes it. Each question is asked
/// once. The word's own question passes on this host, which ends the groups of the probes of
/// this file's other cases. A word that asked behind its probes, or that did not ask, leaves
/// the log of five starts behind the refusal.
#[test]
fn the_word_asks_once_ahead_of_its_first_probe_and_starts_none_where_the_stop_is_refused() {
    let scratch = Scratch::new("lookups-stoppable");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    program(&bin, "cc", COMPILER);
    program(&bin, "pkg-config", PKG_CONFIG);
    let environ = environ(&bin, &log, &[]);
    let file = scratch.0.join("probe");
    let asked = std::cell::Cell::new(0);
    let refusal = "the host refuses the stop";
    let refusing = || {
        asked.set(asked.get() + 1);
        Err(refusal.to_owned())
    };
    assert_eq!(
        behind(refusing, || answered(&environ, &file)),
        Err(refusal.to_owned())
    );
    assert_eq!(asked.get(), 1, "the refusing question");
    assert!(!log.exists(), "a probe started behind a refused question");
    let passing = || {
        asked.set(asked.get() + 1);
        Ok(())
    };
    assert_eq!(
        behind(passing, || answered(&environ, &file)),
        Ok(Vec::new())
    );
    assert_eq!(asked.get(), 2, "the passing question");
    let starts = fs::read_to_string(&log).unwrap();
    assert_eq!(starts.matches("cc [").count(), 4, "{starts}");
    assert_eq!(starts.matches("pkg-config [").count(), 1, "{starts}");
    assert_eq!(stoppable(), Ok(()), "this host's own answer");
}

/// A compiler that starts a helper in a session of its own, writes its own process id and the
/// helper's to `$LOG` and exits 1. The helper sleeps for thirty seconds with the probe's
/// standard error open, outside the probe's process group, so the group's stop does not reach
/// it and the stream does not end with the probe.
const HELD_OUTSIDE: &str = "setsid sleep 30 &\necho \"$$ $!\" > \"$LOG\"\nexit 1\n";

/// A signal that the word records while it waits for the rest of a failed probe's standard
/// error ends that wait. The stand-in is [`HELD_OUTSIDE`], under a limit of one minute: its
/// program exits 1 behind its line, the word ends its group, and a helper outside the group
/// holds the stream open, so the word waits for the stream's end. The case records SIGTERM
/// two seconds behind the line, in that wait, and the word stops with the signal's sentence
/// within fifteen seconds of the record. A word that read no signal in that wait answers with
/// a failed probe once the helper's sleep ends the stream, half a minute on, or waits out its
/// limit. The case ends the helper itself.
#[test]
fn a_signal_recorded_in_the_wait_for_the_rest_of_standard_error_ends_that_wait() {
    let scratch = Scratch::new("lookups-stream-signal");
    let (bin, log) = (scratch.0.join("bin"), scratch.0.join("log"));
    fs::create_dir(&bin).unwrap();
    program(&bin, "cc", HELD_OUTSIDE);
    let file = scratch.0.join("probe");
    let environ = environ(&bin, &log, &[]);
    let headers = names(&["numaif.h"]);
    let during = Interrupt::new();
    let answered = AtomicBool::new(false);
    let began = Instant::now();
    let (answer, line) = std::thread::scope(|scope| {
        let record = scope.spawn(|| {
            loop {
                if written(&log).is_some() {
                    std::thread::sleep(Duration::from_secs(2));
                    if answered.load(Ordering::Acquire) {
                        return Line::Answered;
                    }
                    during.record(libc::SIGTERM);
                    return Line::Stands(Instant::now());
                }
                if answered.load(Ordering::Acquire) {
                    return Line::Answered;
                }
                if began.elapsed() >= READY {
                    return Line::RanOut;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let file = file.as_os_str();
        let answer = failed(&environ, file, &headers, &[], &[], WAIT, &during);
        answered.store(true, Ordering::Release);
        (answer, record.join().expect("the recording thread ends"))
    });
    let helper = written(&log).map(|(_, helper)| helper);
    if let Some(helper) = &helper {
        let ended = std::process::Command::new("kill")
            .args(["-KILL", helper])
            .status();
        assert!(ended.is_ok(), "{ended:?}");
    }
    let Line::Stands(recorded) = line else {
        panic!(
            "no signal was recorded in the wait for the stream ({line:?}); the word answered \
             {answer:?}"
        );
    };
    let behind = recorded.elapsed();
    assert_eq!(
        answer,
        Err("signal 15 ended the wait for the probe cc".to_owned())
    );
    assert!(behind < Duration::from_secs(15), "{behind:?}");
}

/// The operands part at `--libraries` and at `--packages` behind it; a call without either is
/// the usage at exit 2 and starts no probe. So is a call with an operand that no probe can
/// carry: a header that holds `>`, `"`, a line feed or a carriage return, each of which ends
/// the name inside the probe's text, since the preprocessor reads a bare carriage return as
/// the end of a line; a header of 1,400 bytes, whose probe's text is longer than the 4,096
/// bytes the smallest pipe holds; a library or a package that holds a line feed or a carriage
/// return, which would part the one line on which the word names its failed probe; and a
/// package that opens with `-`, which `pkg-config` reads
/// as an option. A word that handed such an operand on answers for another header, as for
/// `a` where it was asked for `a` and `b.h` on two lines, waits on a probe that does not read,
/// prints a failed probe of the library `nu` and a line `ma` behind it,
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
        &["--libraries", "nu\nma", "--packages"],
        &["--libraries", "numa\r", "--packages"],
        &["--libraries", "--packages", "open\nssl"],
        &["--libraries", "--packages", "openssl", "\rx"],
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
