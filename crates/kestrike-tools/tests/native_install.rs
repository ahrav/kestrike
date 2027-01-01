#![cfg(target_os = "linux")]

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::native_install::USAGE;
use kestrike_tools::tools::native_install::cleared::KEPT;
use kestrike_tools::tools::native_install::prefix::LISTED;

use crate::pre_push_checks::push::{fresh, top};
use crate::restart::{bounded, bounded_started, waitable};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const LIMIT: Duration = Duration::from_secs(60);

struct Case(PathBuf);

impl Case {
    fn new() -> Self {
        let made = fresh(scratch_root(), "native-install-");
        Self(fs::canonicalize(&made).unwrap_or_else(|error| panic!("{}: {error}", made.display())))
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).expect("the tool writes UTF-8")
}

fn ran(words: &[&OsStr]) -> (Option<i32>, String, String) {
    let mut command = Command::new(BINARY);
    command.arg(top()).arg("native-install").args(words);
    let output = bounded(command, LIMIT);
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

fn listed(path: &Path) -> bool {
    let bytes = path.as_os_str().as_bytes();
    bytes.iter().all(|byte| LISTED.as_bytes().contains(byte))
}

/// `modules` reads a line that starts with `pub mod `, `pub(crate) mod ` or `mod ` and ends in
/// `;` as a declaration. The first set holds the names declared on the line immediately following
/// `#[cfg(target_os = "linux")]`; the second set includes all names `modules` recognizes.
pub(crate) fn modules(text: &str) -> (BTreeSet<&str>, BTreeSet<&str>) {
    let (mut linux, mut all) = (BTreeSet::new(), BTreeSet::new());
    let mut gated = false;
    for line in text.lines().map(str::trim) {
        let declared = ["pub mod ", "pub(crate) mod ", "mod "]
            .iter()
            .find_map(|start| line.strip_prefix(start))
            .and_then(|rest| rest.strip_suffix(';'));
        if let Some(name) = declared {
            all.insert(name);
            if gated {
                linux.insert(name);
            }
        }
        gated = line == "#[cfg(target_os = \"linux\")]";
    }
    (linux, all)
}

/// The test treats a `crate::` reference to a Linux-only library module as requiring a Linux gate
/// on the enclosing tool module.
/// The test requires `tools/native_install/mod.rs` to declare a public `run` for non-Linux targets.
#[test]
fn a_module_that_names_a_linux_only_library_module_is_built_on_linux_alone() {
    let source = top().join("crates/kestrike-tools/src");
    let read = |path: PathBuf| {
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    };
    let library = read(source.join("lib.rs"));
    let (linux_only, _) = modules(&library);
    assert!(
        linux_only.contains("fis_controller") && !linux_only.contains("tools"),
        "the reader finds the library's Linux gates: {linux_only:?}"
    );
    let tool = source.join("tools/native_install");
    let root = read(tool.join("mod.rs"));
    let (gated, declared) = modules(&root);
    assert_eq!(
        declared,
        BTreeSet::from([
            "answer", "apply", "cleared", "command", "digest", "lookups", "outputs", "prefix",
            "reader", "register", "scratch", "sums"
        ])
    );
    for module in declared {
        let text = read(tool.join(format!("{module}.rs")));
        let named: BTreeSet<&str> = text
            .split("crate::")
            .skip(1)
            .map(|rest| {
                let end = rest.find(|at: char| !(at.is_ascii_alphanumeric() || at == '_'));
                &rest[..end.unwrap_or(rest.len())]
            })
            .filter(|name| linux_only.contains(name))
            .collect();
        assert!(
            named.is_empty() || gated.contains(module),
            "{module}.rs names {named:?}, which the library builds on Linux alone, and mod.rs \
             builds {module} on every system"
        );
    }
    assert!(
        root.contains("#[cfg(not(target_os = \"linux\"))]\npub fn run("),
        "mod.rs holds no `run` for a system other than Linux:\n{root}"
    );
}

#[test]
fn a_command_line_of_another_form_exits_2_with_the_usage() {
    for words in [
        &[][..],
        &["answer"],
        &["answer", "/a"],
        &["arm-part"],
        &["prefix"],
        &["arm-part", "/a", "/b"],
        &["prefix", "/a", "/b"],
        &["patches"],
        &["patches", "/a", "/b"],
        &["archives"],
        &["archives", "/a", "/b"],
        &["apply", "/a", "/b"],
        &["apply", "/a", "/b", "/c", "/d"],
        &["digest-prefixes"],
        &["digest-prefixes", "/a/include", "/a"],
        &[
            "digest-prefixes",
            "/a/include",
            "/a",
            "-I/b/include",
            "-Inative",
        ],
        &["identity"],
        &["identity", "/a", "/b"],
        &["lookups"],
        &["lookups", "/a"],
        &["lookups", "/a", "one.h", "--packages", "four"],
        &["lookups", "/a", "one>.h", "--libraries", "--packages"],
        &["lookups", "/a", "--libraries", "--packages", "--version"],
        &[
            "lookups",
            "/a",
            "--packages",
            "four",
            "--libraries",
            "three",
        ],
        &["header-digest"],
        &["header-digest", "/a", "/b"],
        &["cleared"],
        &["cleared", "--"],
        &["cleared", "true"],
        &["cleared", "true", "--"],
        &["scratch", "/a"],
        &["named-output"],
        &["named-output", "/a", "/b"],
        &["target-line"],
        &["unnamed-outputs"],
        &["unnamed-outputs", "/a"],
        &["unnamed-outputs", "/a", "/b", "/c"],
        &["build", "/a"],
        &["--help"],
    ] {
        let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        let expected = (Some(2), String::new(), format!("{USAGE}\n"));
        assert_eq!(ran(&words), expected, "{words:?}");
    }
}

#[test]
fn arm_part_prints_the_pair_that_the_install_script_pins_for_neoverse_v3() {
    let case = Case::new();
    let register = case.0.join("midr_el1");
    fs::write(&register, "0x00000000410fd841\n").unwrap();
    let words = [OsStr::new("arm-part"), register.as_os_str()];
    assert_eq!(
        ran(&words),
        (Some(0), "0x41 0xd84\n".to_owned(), String::new())
    );
    let script = fs::read_to_string(top().join("crates/spdk-sys/native/install.sh")).unwrap();
    let pins: Vec<&str> = script
        .lines()
        .filter(|line| line.starts_with("NEOVERSE_V3="))
        .collect();
    assert_eq!(pins, ["NEOVERSE_V3=\"0x41 0xd84\""]);
    let absent = case.0.join("absent");
    let words = [OsStr::new("arm-part"), absent.as_os_str()];
    assert_eq!(ran(&words), (Some(0), String::new(), String::new()));
    fs::write(&register, "410fd841\n").unwrap();
    let words = [OsStr::new("arm-part"), register.as_os_str()];
    let line = format!(
        "native-install: {} reads `410fd841\\n`, not `0x` followed by 1 to 16 hexadecimal digits\n",
        register.display()
    );
    assert_eq!(ran(&words), (Some(1), String::new(), line));
}

/// `digest-prefixes` prints one line: `record ` and the record's prefix where the header digest
/// is taken with the install's prefix replaced by it, and `raw` where it is taken of the raw
/// bytes. A record whose include root is `/include` has the empty prefix, which the line holds
/// behind its space, so no answer of the word is an empty one. A record's prefix that holds a
/// line feed is no line, and the word refuses it with one line at exit 1.
#[test]
fn digest_prefixes_prints_the_record_s_prefix_or_raw_on_one_line() {
    let line = |flags: &str| format!("Target: x86_64-unknown-linux-gnu. Flags: {flags} -Inative");
    let install = "/opt/spdk/include";
    for (includedir, prefix, flags, printed) in [
        (
            install,
            "/opt/spdk",
            "-I/usr/local/include -mrtm",
            "record /usr/local\n",
        ),
        (install, "/opt/spdk", "-I/include -mrtm", "record \n"),
        (
            "/include",
            "",
            "-I/usr/local/include -mrtm",
            "record /usr/local\n",
        ),
        (install, "/opt/spdk", "-I/usr/local/INCLUDE -mrtm", "raw\n"),
        (install, "/opt/spdk ", "-I/usr/local/include -mrtm", "raw\n"),
        (install, "/opt/spdk", "-mrtm", "raw\n"),
    ] {
        let line = line(flags);
        let words = ["digest-prefixes", includedir, prefix, &line].map(OsStr::new);
        let expected = (Some(0), printed.to_owned(), String::new());
        assert_eq!(ran(&words), expected, "{includedir:?} {prefix:?} {flags:?}");
    }
    let line = line("-I/usr\n/local/include");
    let words = ["digest-prefixes", install, "/opt/spdk", &line].map(OsStr::new);
    let refusal = "native-install: the record's prefix `/usr\\n/local` is no line of UTF-8 text\n";
    assert_eq!(ran(&words), (Some(1), String::new(), refusal.to_owned()));
    let words = ["digest-prefixes", install, "/opt", &line].map(OsStr::new);
    assert_eq!(ran(&words), (Some(0), "raw\n".to_owned(), String::new()));
}

/// What the word `answer` gives for the query `query` over the metadata path `/metadata`, where
/// `path` is the tool's `PATH`.
fn answered_under(path: &OsStr, query: &[&str]) -> (Option<i32>, String, String) {
    let mut command = Command::new(BINARY);
    command
        .arg(top())
        .args(["native-install", "answer", "/metadata"]);
    command.args(query).env("PATH", path);
    let output = bounded(command, LIMIT);
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

/// [`answered_under`] a `PATH` that `bin`, a directory that holds a stand-in `pkg-config`, leads.
fn answered(bin: &Path, query: &[&str]) -> (Option<i32>, String, String) {
    answered_under(&crate::rust_lane::led_by(bin), query)
}

/// `answer METADATA ARGUMENT...` starts `pkg-config` with the ARGUMENTs and with both of its
/// search path variables set to METADATA, and prints the words of the answer one a line: the
/// flags' four, parted in the answer by one space and by two, and the one word of a value. The
/// `--exists` query answers by its exit status, so the word prints nothing at exit 0 whatever the
/// stand-in printed. The word reads both streams at once and standard error no further than the
/// bound: a stand-in whose child writes 4 MiB to standard error ahead of its answer meets the
/// closed pipe, the child leaves no mark of a whole write, and the word prints the answer.
/// Every other outcome is one line on standard error at exit 1, with nothing on standard
/// output: a query that printed its line and exited 3, by the query, the status and what the
/// stand-in wrote to standard error; a stand-in that itself writes past the bound to standard
/// error ahead of its answer, which the closed pipe ends, by the bound and that stream's name;
/// an answer that holds a tab, by the query, the byte and its offset; a stand-in that writes an
/// answer of 4 MiB, by the bound, with no mark of a whole write, so the word read no further
/// than the bound; a query outside the reader's lists, for which the word starts no
/// `pkg-config`, with a line feed and bytes above ASCII of such a query written escaped on the
/// refusal's one line; and a `PATH` that holds no `pkg-config`, by the query and the error of
/// its start.
#[test]
fn answer_prints_the_words_of_an_answer_one_a_line_and_one_refusal_line_for_every_other() {
    const TABLE: &str =
        "of the table of an answer in crates/kestrike-tools/src/tools/native_install/reader.rs)";
    let case = Case::new();
    let started = case.0.join("started");
    let stand_in = format!(
        concat!(
            "#!/usr/bin/env bash\n",
            "printf '%s %s\\n' \"$PKG_CONFIG_PATH\" \"$PKG_CONFIG_LIBDIR\" >> {}\n",
            "case \"$*\" in\n",
            "  '--cflags libdpdk spdk_nvme spdk_env_dpdk')",
            " echo '-I/x/include  -include rte_config.h -mcpu=stub ' ;;\n",
            "  '--variable=prefix libdpdk') echo /x ;;\n",
            "  '--variable=includedir libdpdk')",
            " head -c 4194304 /dev/zero >&2 && : > \"$0.said\"; echo /x/include ;;\n",
            "  '--print-errors --exists libdpdk') echo 25.03.0 ;;\n",
            "  '--static --libs libdpdk') echo '-L/x/lib -lm'; echo gone >&2; exit 3 ;;\n",
            "  '--variable=libdir libdpdk') printf '/x\\tlib\\n' ;;\n",
            "  '--libs-only-L spdk_nvme')",
            " head -c 4194304 /dev/zero | tr '\\0' a && : > \"$0.answered\" ;;\n",
            "  '--modversion libdpdk')",
            " for _ in {{1..512}}; do printf '%08191d\\n' 0 >&2; done; echo 25.03.0 ;;\n",
            "esac\n",
        ),
        crate::restart::shell_word(&started)
    );
    crate::restart::executable(&case.0.join("pkg-config"), &stand_in);
    let printed = |lines: &str| (Some(0), lines.to_owned(), String::new());
    let flags = ["--cflags", "libdpdk", "spdk_nvme", "spdk_env_dpdk"];
    let four = "-I/x/include\n-include\nrte_config.h\n-mcpu=stub\n";
    assert_eq!(answered(&case.0, &flags), printed(four));
    let prefix = ["--variable=prefix", "libdpdk"];
    assert_eq!(answered(&case.0, &prefix), printed("/x\n"));
    let exists = ["--print-errors", "--exists", "libdpdk"];
    assert_eq!(answered(&case.0, &exists), printed(""));
    let starts = fs::read_to_string(&started).unwrap();
    assert_eq!(starts, "/metadata /metadata\n".repeat(3));
    let includedir = ["--variable=includedir", "libdpdk"];
    assert_eq!(answered(&case.0, &includedir), printed("/x/include\n"));
    assert!(
        !case.0.join("pkg-config.said").exists(),
        "the word read 4 MiB of standard error"
    );
    let refused = |what: &str| (Some(1), String::new(), format!("native-install: {what}\n"));
    assert_eq!(
        answered(&case.0, &["--modversion", "libdpdk"]),
        refused(&format!(
            "pkg-config --modversion libdpdk wrote more than 65536 bytes to standard error, \
             which the reader closes at that bound, and did not exit 0 (row A2 {TABLE}"
        ))
    );
    assert_eq!(
        answered(&case.0, &["--static", "--libs", "libdpdk"]),
        refused(&format!(
            "pkg-config --static --libs libdpdk ended with status 3 (row A1 {TABLE}: gone"
        ))
    );
    assert_eq!(
        answered(&case.0, &["--variable=libdir", "libdpdk"]),
        refused(&format!(
            "pkg-config --variable=libdir libdpdk answered the byte 0x09 at offset 2, which is \
             neither a space nor a byte of a word, 0x21 to 0x7e without the backslash (row A4 \
             {TABLE}"
        ))
    );
    assert_eq!(
        answered(&case.0, &["--libs-only-L", "spdk_nvme"]),
        refused(&format!(
            "pkg-config --libs-only-L spdk_nvme answered more than 65536 bytes (row A2 {TABLE}"
        ))
    );
    assert!(
        !case.0.join("pkg-config.answered").exists(),
        "the word read 4 MiB behind the byte above the bound"
    );
    fs::remove_file(&started).unwrap();
    assert_eq!(
        answered(&case.0, &["--variable=prefix", "spdk_nvme"]),
        refused(&format!(
            "pkg-config --variable=prefix spdk_nvme is no query of the reader (row A1 {TABLE}"
        ))
    );
    assert_eq!(
        answered(&case.0, &["--variable=prefix", "lib\ndpdk\u{e9}"]),
        refused(&format!(
            "pkg-config --variable=prefix lib\\ndpdk\\xc3\\xa9 is no query of the reader (row A1 \
             {TABLE}"
        ))
    );
    assert!(
        !started.exists(),
        "the word started pkg-config for a query outside the reader's lists"
    );
    let empty = case.0.join("empty");
    fs::create_dir(&empty).unwrap();
    let (code, output, said) = answered_under(empty.as_os_str(), &prefix);
    let unstarted = "native-install: pkg-config --variable=prefix libdpdk gave no answer: ";
    assert_eq!((code, output.as_str()), (Some(1), ""), "{said}");
    assert!(
        said.starts_with(unstarted) && said.ends_with(&format!(" (row A1 {TABLE}\n")),
        "{said}"
    );
}

/// The word starts `pkg-config` in an emptied environment: the tool's `PATH`, by which the
/// program is found, and the two search path variables set to METADATA. pkgconf drops a flag
/// that names a directory of `CPATH`, of `C_INCLUDE_PATH` or of `LIBRARY_PATH`, moves each path
/// under `PKG_CONFIG_SYSROOT_DIR` and takes a variable's value from `PKG_CONFIG_<MODULE>_<NAME>`,
/// so a variable of the word's caller would change an answer that the caller's build, which
/// names none of them to Cargo, took otherwise. The stand-in writes the environment it was
/// started with, as `/proc` holds it for the stand-in's own process: of those variables and of
/// `HOME` it holds none, and it holds the three the word gives it.
#[test]
fn answer_starts_pkg_config_under_the_tool_s_path_and_the_two_search_paths_alone() {
    let case = Case::new();
    let started = case.0.join("started");
    let stand_in = format!(
        "#!/usr/bin/env bash\ntr '\\0' '\\n' < \"/proc/$$/environ\" > {}\necho /x\n",
        crate::restart::shell_word(&started)
    );
    crate::restart::executable(&case.0.join("pkg-config"), &stand_in);
    let path = crate::rust_lane::led_by(&case.0);
    let mut command = Command::new(BINARY);
    command
        .arg(top())
        .args(["native-install", "answer", "/metadata"])
        .args(["--variable=prefix", "libdpdk"])
        .env("PATH", &path)
        .env("HOME", &case.0)
        .env("CPATH", "/x/include")
        .env("C_INCLUDE_PATH", "/x/include")
        .env("LIBRARY_PATH", "/x/lib")
        .env("PKG_CONFIG_SYSROOT_DIR", "/sysroot")
        .env("PKG_CONFIG_LIBDPDK_PREFIX", "/elsewhere");
    let output = bounded(command, LIMIT);
    let (answer, said) = (text(output.stdout), text(output.stderr));
    assert_eq!(
        (output.status.code(), answer.as_str()),
        (Some(0), "/x\n"),
        "{said}"
    );
    let held = fs::read_to_string(&started).unwrap();
    let mut held: Vec<&str> = held.lines().collect();
    held.sort_unstable();
    let given = format!("PATH={}", path.to_str().unwrap());
    assert_eq!(
        held,
        [
            given.as_str(),
            "PKG_CONFIG_LIBDIR=/metadata",
            "PKG_CONFIG_PATH=/metadata"
        ]
    );
}

/// The word refuses a METADATA that is no UTF-8 ahead of any start of `pkg-config`, as the build
/// of `spdk-sys` refuses such a value of `SPDK_PKG_CONFIG_PATH` by the variable's name:
/// `regenerate.sh` and the lane ask through the word, and a word that started `pkg-config` over
/// such a value gave them an install that the build does not read. The byte stands in a first
/// entry, ahead of an entry that a stand-in would answer over; the stand-in leaves a mark where
/// it starts, and none stands behind the refusal. The same value without the byte is answered,
/// and so is a value that is UTF-8 outside ASCII, which the build takes as it takes the first: a
/// word that held the value to ASCII refused an install the build reads.
#[test]
fn answer_refuses_a_metadata_path_that_is_no_utf8_ahead_of_any_start_of_pkg_config() {
    use std::os::unix::ffi::OsStrExt;
    let case = Case::new();
    let started = case.0.join("started");
    let stand_in = format!(
        "#!/usr/bin/env bash\n: > {}\necho /x\n",
        crate::restart::shell_word(&started)
    );
    crate::restart::executable(&case.0.join("pkg-config"), &stand_in);
    let path = crate::rust_lane::led_by(&case.0);
    let asked = |metadata: &OsStr| {
        let mut command = Command::new(BINARY);
        command
            .arg(top())
            .args(["native-install", "answer"])
            .arg(metadata)
            .args(["--variable=prefix", "libdpdk"])
            .env("PATH", &path)
            .env("HOME", &case.0);
        let output = bounded(command, LIMIT);
        (
            output.status.code(),
            text(output.stdout),
            text(output.stderr),
        )
    };
    let (code, answer, said) = asked(OsStr::from_bytes(b"/a\xff:/metadata"));
    assert_eq!((code, answer.as_str()), (Some(1), ""), "{said}");
    assert_eq!(
        said,
        "native-install: the metadata path `/a\\xff:/metadata` is no UTF-8, and the build of \
         spdk-sys reads no install over such a value of SPDK_PKG_CONFIG_PATH\n"
    );
    assert!(!started.exists(), "the word started pkg-config");
    let (code, answer, said) = asked(OsStr::new("/a:/metadata"));
    assert_eq!((code, answer.as_str()), (Some(0), "/x\n"), "{said}");
    assert!(started.exists(), "the stand-in was not started");
    fs::remove_file(&started).unwrap();
    let (code, answer, said) = asked(OsStr::new("/caf\u{e9}:/metadata"));
    assert_eq!((code, answer.as_str()), (Some(0), "/x\n"), "{said}");
    assert!(started.exists(), "the stand-in was not started");
}

/// The word refuses a METADATA with an entry that is no absolute path ahead of any start of
/// `pkg-config`, by the build's own test of `SPDK_PKG_CONFIG_PATH`: the build of `spdk-sys`
/// refuses such a value by the variable's name, and `crates/spdk-sys/native/install.sh record`
/// over a prefix that holds a colon asks over such a list. A word that started `pkg-config`
/// over it gave its caller an install that the build does not read. Refused, each by the value
/// and the entry: a relative entry behind an absolute one, a relative value, and an empty
/// entry at the value's end, at its start and as the whole value. The stand-in leaves a mark
/// where it starts, and none stands behind a refusal. A value of two absolute entries is
/// answered.
#[test]
fn answer_refuses_a_metadata_path_with_an_entry_that_is_no_absolute_path() {
    let case = Case::new();
    let started = case.0.join("started");
    let stand_in = format!(
        "#!/usr/bin/env bash\n: > {}\necho /x\n",
        crate::restart::shell_word(&started)
    );
    crate::restart::executable(&case.0.join("pkg-config"), &stand_in);
    let path = crate::rust_lane::led_by(&case.0);
    let asked = |metadata: &str| {
        let mut command = Command::new(BINARY);
        command
            .arg(top())
            .args(["native-install", "answer", metadata])
            .args(["--variable=prefix", "libdpdk"])
            .env("PATH", &path)
            .env("HOME", &case.0);
        let output = bounded(command, LIMIT);
        (
            output.status.code(),
            text(output.stdout),
            text(output.stderr),
        )
    };
    for (metadata, entry) in [
        (
            "/usr/local/lib/pkgconfig:relative/lib/pkgconfig",
            "relative/lib/pkgconfig",
        ),
        ("relative", "relative"),
        ("/metadata:", ""),
        (":/metadata", ""),
        ("", ""),
    ] {
        let reason = format!(
            "native-install: the metadata path `{metadata}` holds the entry `{entry}`, which is \
             no absolute path, and the build of spdk-sys reads no install over such a value of \
             SPDK_PKG_CONFIG_PATH\n"
        );
        assert_eq!(
            asked(metadata),
            (Some(1), String::new(), reason),
            "{metadata:?}"
        );
        assert!(
            !started.exists(),
            "{metadata:?}: the word started pkg-config"
        );
    }
    let (code, answer, said) = asked("/a:/metadata");
    assert_eq!((code, answer.as_str()), (Some(0), "/x\n"), "{said}");
    assert!(started.exists(), "the stand-in was not started");
}

/// `target-line RECORD...` prints the target line of each record, one a line in the records'
/// order: the first line that opens with `Target: `, without the carriage return that ends it
/// ahead of its line feed, also where the record ends short of a line feed, and an empty line
/// for a record that holds none. The build of `spdk-sys` reads a record only where that line is
/// words of the bytes 0x21 to 0x7E without the backslash, parted by single spaces, so the word
/// refuses every other line by the record's path and the line's bytes, with nothing printed: a
/// tab or two spaces between two flags, a space at the line's end, a byte above ASCII, a
/// backslash, a NUL byte, 0x7F, and a carriage return inside the line or at the end of a record
/// that ends short of a line feed. A refused record behind one that is read leaves no line of
/// the first, and a link, a directory and an absent file are refused by their paths.
#[test]
fn target_line_prints_each_record_s_target_line_and_refuses_one_outside_the_build_s_form() {
    const PLAIN: &str = "Target: x. Flags: -I/a/include -Inative";
    let case = Case::new();
    let record = |name: &str, bytes: &[u8]| {
        let path = case.0.join(name);
        fs::write(&path, bytes).unwrap();
        path
    };
    let rest = "Header digest: 1\nOutput: 0123456789abcdef\n";
    let read = [
        ("plain", format!("{PLAIN}\n{rest}"), PLAIN),
        ("returned", format!("{PLAIN}\r\n{rest}"), PLAIN),
        (
            "second",
            format!("Note: n\n{PLAIN}\nTarget: y. Flags: -Inative\n"),
            PLAIN,
        ),
        ("unended", format!("{rest}{PLAIN}"), PLAIN),
        ("none", rest.to_owned(), ""),
    ];
    let mut every = vec![OsStr::new("target-line")];
    let paths: Vec<PathBuf> = read
        .iter()
        .map(|(name, bytes, _)| record(name, bytes.as_bytes()))
        .collect();
    for ((name, _, line), path) in read.iter().zip(&paths) {
        let words = [OsStr::new("target-line"), path.as_os_str()];
        let printed = (Some(0), format!("{line}\n"), String::new());
        assert_eq!(ran(&words), printed, "{name}");
        every.push(path.as_os_str());
    }
    let lines: String = read
        .iter()
        .map(|(_, _, line)| format!("{line}\n"))
        .collect();
    assert_eq!(ran(&every), (Some(0), lines, String::new()));
    let refused = |path: &Path, line: &str| {
        let reason = format!(
            "native-install: {} holds the target line `{line}`, which is other than words of \
             the bytes 0x21 to 0x7e without the backslash, parted by single spaces\n",
            path.display()
        );
        (Some(1), String::new(), reason)
    };
    let rows: [(&str, &[u8], &str); 9] = [
        (
            "tab",
            b"Target: x. Flags: -I/a/include\t-Inative\n",
            "Target: x. Flags: -I/a/include\\t-Inative",
        ),
        (
            "spaces",
            b"Target: x. Flags: -I/a/include  -Inative\n",
            "Target: x. Flags: -I/a/include  -Inative",
        ),
        (
            "ended",
            b"Target: x. Flags: -Inative \n",
            "Target: x. Flags: -Inative ",
        ),
        (
            "accent",
            b"Target: x. Flags: -I/caf\xc3\xa9 -Inative\n",
            "Target: x. Flags: -I/caf\\xc3\\xa9 -Inative",
        ),
        (
            "backslash",
            b"Target: x. Flags: -I/a\\ b -Inative\n",
            "Target: x. Flags: -I/a\\\\ b -Inative",
        ),
        (
            "nul",
            b"Target: x. Flags: -Ina\0tive\n",
            "Target: x. Flags: -Ina\\x00tive",
        ),
        (
            "delete",
            b"Target: x. Flags: -Ina\x7ftive\n",
            "Target: x. Flags: -Ina\\x7ftive",
        ),
        (
            "inside",
            b"Target: x.\rFlags: -Inative\n",
            "Target: x.\\rFlags: -Inative",
        ),
        (
            "short",
            b"Target: x. Flags: -Inative\r",
            "Target: x. Flags: -Inative\\r",
        ),
    ];
    for (name, bytes, line) in rows {
        let path = record(name, bytes);
        let words = [OsStr::new("target-line"), path.as_os_str()];
        assert_eq!(ran(&words), refused(&path, line), "{name}");
        let behind = [
            OsStr::new("target-line"),
            paths[0].as_os_str(),
            path.as_os_str(),
        ];
        assert_eq!(ran(&behind), refused(&path, line), "{name} behind a record");
    }
    let link = case.0.join("linked");
    std::os::unix::fs::symlink("plain", &link).unwrap();
    for irregular in [&link, &case.0] {
        let words = [OsStr::new("target-line"), irregular.as_os_str()];
        let reason = format!(
            "native-install: {} is no regular file\n",
            irregular.display()
        );
        assert_eq!(ran(&words), (Some(1), String::new(), reason));
    }
    let absent = case.0.join("absent");
    let (code, printed, said) = ran(&[OsStr::new("target-line"), absent.as_os_str()]);
    let unread = format!("native-install: reading {} failed: ", absent.display());
    assert_eq!((code, printed.as_str()), (Some(1), ""), "{said}");
    assert!(said.starts_with(&unread), "{said}");
}

/// `header-digest RECORD` prints the header digest of a record: the value of its first line
/// that opens with `Header digest: `, as the build of `spdk-sys` takes it, without the carriage
/// return that ends the line ahead of its line feed, also where the record ends short of a line
/// feed. The build compares that value with a digest of 64 lowercase hexadecimal digits, so the
/// word refuses every other value by the record's path and the value's bytes, with nothing
/// printed: a NUL byte among the digits or in the place of one, which a shell's reading of the
/// line would drop, a digit short, a digit more, a capital, and a carriage return at the end of
/// a record that
/// ends short of a line feed. A record with no such line, a link and an absent file are refused
/// by their paths.
#[test]
fn header_digest_prints_a_record_s_header_digest_and_refuses_a_value_of_another_form() {
    let case = Case::new();
    let record = |name: &str, bytes: &[u8]| {
        let path = case.0.join(name);
        fs::write(&path, bytes).unwrap();
        path
    };
    let digest = "0123456789abcdef".repeat(4);
    let head = "Target: x. Flags: -Inative";
    let read = [
        (
            "plain",
            format!("{head}\nHeader digest: {digest}\nOutput: 0123456789abcdef\n"),
        ),
        (
            "returned",
            format!("{head}\r\nHeader digest: {digest}\r\nOutput: 0123456789abcdef\r\n"),
        ),
        (
            "second",
            format!(
                "Header digest: {digest}\nHeader digest: {}\n",
                "1".repeat(64)
            ),
        ),
        ("unended", format!("{head}\nHeader digest: {digest}")),
    ];
    for (name, bytes) in &read {
        let path = record(name, bytes.as_bytes());
        let words = [OsStr::new("header-digest"), path.as_os_str()];
        let printed = (Some(0), format!("{digest}\n"), String::new());
        assert_eq!(ran(&words), printed, "{name}");
    }
    let (ahead, behind) = digest.split_at(32);
    let rows = [
        (
            "nul",
            format!("{ahead}\0{behind}"),
            format!("{ahead}\\x00{behind}"),
        ),
        (
            "replaced",
            format!("{ahead}\0{}", &behind[1..]),
            format!("{ahead}\\x00{}", &behind[1..]),
        ),
        ("short", digest[1..].to_owned(), digest[1..].to_owned()),
        ("long", format!("{digest}0"), format!("{digest}0")),
        ("capital", digest.to_uppercase(), digest.to_uppercase()),
        ("empty", String::new(), String::new()),
    ];
    let refused = |path: &Path, value: &str| {
        let reason = format!(
            "native-install: {} holds the header digest `{value}`, which is other than 64 \
             lowercase hexadecimal digits\n",
            path.display()
        );
        (Some(1), String::new(), reason)
    };
    for (name, value, shown) in &rows {
        let path = record(name, format!("{head}\nHeader digest: {value}\n").as_bytes());
        let words = [OsStr::new("header-digest"), path.as_os_str()];
        assert_eq!(ran(&words), refused(&path, shown), "{name}");
    }
    let short = record("cut", format!("Header digest: {digest}\r").as_bytes());
    let words = [OsStr::new("header-digest"), short.as_os_str()];
    assert_eq!(ran(&words), refused(&short, &format!("{digest}\\r")));
    let none = record(
        "none",
        format!("{head}\nOutput: 0123456789abcdef\n").as_bytes(),
    );
    let reason = format!(
        "native-install: {} holds no `Header digest: ` line\n",
        none.display()
    );
    let words = [OsStr::new("header-digest"), none.as_os_str()];
    assert_eq!(ran(&words), (Some(1), String::new(), reason));
    let link = case.0.join("linked");
    std::os::unix::fs::symlink("plain", &link).unwrap();
    let reason = format!("native-install: {} is no regular file\n", link.display());
    let words = [OsStr::new("header-digest"), link.as_os_str()];
    assert_eq!(ran(&words), (Some(1), String::new(), reason));
    let absent = case.0.join("absent");
    let (code, printed, said) = ran(&[OsStr::new("header-digest"), absent.as_os_str()]);
    let unread = format!("native-install: reading {} failed: ", absent.display());
    assert_eq!((code, printed.as_str()), (Some(1), ""), "{said}");
    assert!(said.starts_with(&unread), "{said}");
}

/// The build of `spdk-sys` decodes a whole record as UTF-8 ahead of any of its lines and reads
/// no record where one is none. `target-line` and `header-digest` judged the one line they
/// print: over a record with a line `Note: ` and the byte 0xFF beside a target line and a
/// header digest of the build's forms, each printed its value at exit 0, so
/// `crates/spdk-sys/native/install.sh record` could write a lineage into a record that no build
/// reads. Both words refuse such a record by its path and the offset of the byte, with nothing
/// printed, under line feeds and under carriage returns and line feeds, and `target-line`
/// refuses it behind a record it reads. `named-output` reads the record's bytes as they stand
/// and prints its output's name.
#[test]
fn target_line_and_header_digest_refuse_a_record_that_is_no_utf8() {
    let case = Case::new();
    let digest = "0123456789abcdef".repeat(4);
    let head = "Target: x. Flags: -I/a/include -Inative";
    let plain = case.0.join("plain");
    fs::write(&plain, format!("{head}\nHeader digest: {digest}\n")).unwrap();
    for (name, end) in [("fed", "\n"), ("returned", "\r\n")] {
        let mut bytes = format!("{head}{end}Note: ").into_bytes();
        let at = bytes.len();
        bytes.push(0xff);
        let rest = format!("{end}Header digest: {digest}{end}Output: 0123456789abcdef{end}");
        bytes.extend_from_slice(rest.as_bytes());
        let path = case.0.join(name);
        fs::write(&path, bytes).unwrap();
        let reason = format!(
            "native-install: {} is no UTF-8 at byte {at}, and the build of spdk-sys reads no \
             install record that is none\n",
            path.display()
        );
        let refused = (Some(1), String::new(), reason);
        for word in ["target-line", "header-digest"] {
            let words = [OsStr::new(word), path.as_os_str()];
            assert_eq!(ran(&words), refused, "{word} {name}");
        }
        let behind = [
            OsStr::new("target-line"),
            plain.as_os_str(),
            path.as_os_str(),
        ];
        assert_eq!(ran(&behind), refused, "{name} behind a record");
        let named = (Some(0), "0123456789abcdef\n".to_owned(), String::new());
        let words = [OsStr::new("named-output"), path.as_os_str()];
        assert_eq!(ran(&words), named, "{name}");
    }
}

/// `build` of the install script refuses an answer of the word `prefix` that holds a byte outside
/// its own `LISTED`, so the script's list is the tool's.
#[test]
fn the_install_script_holds_the_byte_list_of_the_tool() {
    let script = fs::read_to_string(top().join("crates/spdk-sys/native/install.sh")).unwrap();
    let lists: Vec<&str> = script
        .lines()
        .filter(|line| line.starts_with("LISTED="))
        .collect();
    assert_eq!(lists, [format!("LISTED={LISTED}")]);
}

#[test]
fn prefix_prints_the_resolved_path_and_the_judged_directory_and_refuses_with_one_line_at_exit_1() {
    use std::os::unix::fs::MetadataExt;
    let case = Case::new();
    let root = &case.0;
    fs::write(root.join("entry"), "").unwrap();
    let spelled = root.join("./absent");
    let (code, stdout, stderr) = ran(&[OsStr::new("prefix"), spelled.as_os_str()]);
    if !listed(root) {
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
        assert!(
            stderr.starts_with("native-install: ") && stderr.contains(" holds the byte `"),
            "the scratch root {} holds a byte outside the list, so the PREFIX is refused for \
             that byte: {stderr}",
            root.display()
        );
        return;
    }
    let numbers = |directory: &Path| {
        let found = fs::metadata(directory).unwrap();
        format!("{} {}", found.dev(), found.ino())
    };
    let printed = format!("{}/absent\nparent {}\n", root.display(), numbers(root));
    assert_eq!((code, stdout, stderr), (Some(0), printed, String::new()));
    let empty = root.join("empty");
    fs::create_dir(&empty).unwrap();
    let printed = format!("{}\ndirectory {}\n", empty.display(), numbers(&empty));
    let words = [OsStr::new("prefix"), empty.as_os_str()];
    assert_eq!(ran(&words), (Some(0), printed, String::new()));
    let stat = Command::new("stat")
        .args(["-L", "-c", "%d %i", "--"])
        .arg(&empty)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&stat.stdout),
        format!("{}\n", numbers(&empty))
    );
    fs::remove_dir(&empty).unwrap();
    let through = format!("/proc/self/root{}/absent", root.display());
    let line = format!(
        "native-install: {through} passes through /proc, a name the kernel resolves for each \
         process on its own; name PREFIX by a path every process of the build resolves alike\n"
    );
    let words = [OsStr::new("prefix"), OsStr::new(&through)];
    assert_eq!(ran(&words), (Some(1), String::new(), line));
    let line = format!(
        "native-install: {} is occupied; the controlled build installs into an empty PREFIX\n",
        root.display()
    );
    let words = [OsStr::new("prefix"), root.as_os_str()];
    assert_eq!(ran(&words), (Some(1), String::new(), line));
    let dollar = root.join("a$b");
    let (code, stdout, stderr) = ran(&[OsStr::new("prefix"), dollar.as_os_str()]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    let head = format!("native-install: {} holds the byte `$`; ", dollar.display());
    assert!(stderr.starts_with(&head), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
}

fn sums(directory: &Path, names: &[&OsStr]) -> String {
    let mut command = Command::new("sha256sum");
    command.arg("--").args(names).current_dir(directory);
    let output = bounded(command, LIMIT);
    assert!(output.status.success(), "sha256sum {names:?}");
    String::from_utf8(output.stdout).expect("sha256sum writes UTF-8")
}

#[test]
fn archives_and_patches_print_the_lines_and_the_digest_of_the_host_s_sha256sum() {
    let case = Case::new();
    let lib = case.0.join("lib");
    let patches = case.0.join("root/patches");
    fs::create_dir_all(&lib).unwrap();
    fs::create_dir_all(&patches).unwrap();
    let ordered = ["-lead.a", "a\nb.a", "a b.a", "a\\b.a", "libB.a", "liba.a"];
    for (at, name) in ordered.iter().rev().enumerate() {
        fs::write(lib.join(name), format!("archive {at}")).unwrap();
    }
    fs::write(lib.join(".hidden.a"), "hidden").unwrap();
    fs::write(lib.join("liba.so"), "shared").unwrap();
    let names: Vec<&OsStr> = ordered.iter().map(OsStr::new).collect();
    let expected = sums(&lib, &names);
    assert_eq!(expected.lines().count(), ordered.len(), "{expected}");
    let printed = ran(&[OsStr::new("archives"), lib.as_os_str()]);
    assert_eq!(printed, (Some(0), expected, String::new()));
    let ordered = [
        "patches/-lead.patch",
        "patches/0001 a.patch",
        "patches/0002-b.patch",
    ];
    for (at, name) in ordered.iter().rev().enumerate() {
        fs::write(case.0.join("root").join(name), format!("patch {at}")).unwrap();
    }
    let names: Vec<&OsStr> = ordered.iter().map(OsStr::new).collect();
    let lines = sums(&case.0.join("root"), &names);
    assert_eq!(lines.lines().count(), ordered.len(), "{lines}");
    let digest = format!("{}\n", hexdigest(lines.as_bytes()));
    let root = case.0.join("root");
    let printed = ran(&[OsStr::new("patches"), root.as_os_str()]);
    assert_eq!(printed, (Some(0), digest, String::new()));
}

fn quiet(command: &mut Command) -> &mut Command {
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
}

fn git(tree: &Path, words: &[&str]) {
    let mut command = Command::new("git");
    quiet(command.arg("-C").arg(tree).args(words));
    let output = bounded(command, LIMIT);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {words:?}: {stderr}");
}

fn staged(tree: &Path, path: &str) -> String {
    let mut command = Command::new("git");
    quiet(
        command
            .arg("-C")
            .arg(tree)
            .arg("show")
            .arg(format!(":{path}")),
    );
    let output = bounded(command, LIMIT);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git show :{path}: {stderr}");
    text(output.stdout)
}

fn applied(
    directory: &Path,
    root: &Path,
    copy: &Path,
    tree: &Path,
) -> (Option<i32>, String, String) {
    let mut command = Command::new(BINARY);
    command.arg(top()).args(["native-install", "apply"]);
    quiet(command.args([root, copy, tree]).current_dir(directory));
    let output = bounded(command, LIMIT);
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

fn change(from: &str, to: &str) -> String {
    format!("--- a/file\n+++ b/file\n@@ -1 +1 @@\n-{from}\n+{to}\n")
}

#[test]
fn apply_applies_a_copy_of_each_patch_in_byte_order_and_prints_the_digest_of_the_copies() {
    let case = Case::new();
    let (root, tree) = (case.0.join("root"), case.0.join("tree"));
    let file = tree.join("file");
    fs::create_dir_all(root.join("patches")).unwrap();
    fs::create_dir(&tree).unwrap();
    git(&tree, &["init", "--quiet"]);
    fs::write(&file, "one\n").unwrap();
    git(&tree, &["add", "file"]);
    let set = [
        ("0002-second.patch", change("two", "three")),
        ("0001-first.patch", change("one", "two")),
    ];
    for (name, patch) in &set {
        fs::write(root.join("patches").join(name), patch).unwrap();
    }
    let (code, digest, stderr) = ran(&[OsStr::new("patches"), root.as_os_str()]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    let copy = case.0.join("copy");
    let first = applied(&case.0, &root, &copy, &tree);
    assert_eq!(first, (Some(0), digest.clone(), String::new()));
    assert_eq!(fs::read_to_string(&file).unwrap(), "three\n");
    assert_eq!(
        staged(&tree, "file"),
        "one\n",
        "the apply changed the index"
    );
    for (name, patch) in &set {
        let copied = fs::read_to_string(copy.join("patches").join(name)).unwrap();
        assert_eq!(&copied, patch, "{name}");
    }
    let again = applied(&case.0, &root, &copy, &tree);
    let line = format!(
        "native-install: {} cannot be made: File exists (os error 17)\n",
        copy.display()
    );
    assert_eq!(again, (Some(1), String::new(), line));
    let other = case.0.join("other");
    let (code, stdout, stderr) = applied(&case.0, &root, &other, &tree);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    let head = format!("native-install: git -C {} apply ", tree.display());
    assert!(stderr.starts_with(&head), "{stderr}");
    assert!(!stderr.contains("--index"), "{stderr}");
    assert!(
        stderr.contains("/other/patches/0001-first.patch: "),
        "{stderr}"
    );
    assert!(other.join("patches/0002-second.patch").is_file());
    assert_eq!(fs::read_to_string(&file).unwrap(), "three\n");
    fs::remove_file(root.join("patches/0001-first.patch")).unwrap();
    fs::write(
        root.join("patches/0002-second.patch"),
        change("three", "four"),
    )
    .unwrap();
    let (code, later, stderr) = ran(&[OsStr::new("patches"), root.as_os_str()]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_ne!(later, digest);
    let relative = applied(&case.0, &root, Path::new("relative"), &tree);
    assert_eq!(relative, (Some(0), later, String::new()));
    assert_eq!(fs::read_to_string(&file).unwrap(), "four\n");
    assert!(case.0.join("relative/patches/0002-second.patch").is_file());
}

fn started(
    directory: &Path,
    variables: &[(&str, &OsStr)],
    words: &[&OsStr],
    input: Stdio,
) -> (Option<i32>, String, String) {
    waitable().expect("SIGCHLD keeps a child's status");
    let mut command = Command::new(BINARY);
    command
        .arg(top())
        .arg("native-install")
        .args(words)
        .current_dir(directory)
        .env_clear()
        .envs(variables.iter().copied())
        .process_group(0)
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = bounded_started(command.spawn().expect("the binary starts"), LIMIT);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the run writes UTF-8");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

/// `identity` prints the device and inode of the entry its path resolves to, in the decimal form
/// of `stat -c '%d %i'` and of the second line of `prefix`. If path resolution fails, `identity`
/// writes one diagnostic line to stderr and exits with status 1.
#[test]
fn identity_prints_the_numbers_of_the_entry_its_path_resolves_to_as_prefix_and_stat_print_them() {
    use std::os::unix::fs::{MetadataExt, symlink};
    let case = Case::new();
    let root = &case.0;
    let empty = root.join("empty");
    fs::create_dir(&empty).unwrap();
    symlink("empty", root.join("link")).unwrap();
    symlink("absent", root.join("dangling")).unwrap();
    let found = fs::metadata(&empty).unwrap();
    let numbers = format!("{} {}\n", found.dev(), found.ino());
    let above = fs::metadata(root).unwrap();
    assert_ne!((found.dev(), found.ino()), (above.dev(), above.ino()));
    let word = OsStr::new("identity");
    let printed = (Some(0), numbers.clone(), String::new());
    assert_eq!(ran(&[word, empty.as_os_str()]), printed);
    assert_eq!(ran(&[word, root.join("link").as_os_str()]), printed);
    let here = started(&empty, &[], &[word, OsStr::new(".")], Stdio::null());
    assert_eq!(here, printed);
    let stat = Command::new("stat")
        .args(["-c", "%d %i", "--"])
        .arg(&empty)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&stat.stdout), numbers);
    if listed(root) {
        let (code, stdout, stderr) = ran(&[OsStr::new("prefix"), empty.as_os_str()]);
        assert_eq!(code, Some(0), "{stderr}");
        let second = format!("directory {numbers}");
        assert_eq!(stdout.split_once('\n').map(|lines| lines.1), Some(&*second));
    }
    for name in ["absent", "dangling"] {
        let path = root.join(name);
        let (code, stdout, stderr) = ran(&[word, path.as_os_str()]);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{name}: {stderr}");
        let head = format!("native-install: {} cannot be looked up: ", path.display());
        assert!(stderr.starts_with(&head), "{name}: {stderr}");
        assert_eq!(stderr.lines().count(), 1, "{name}: {stderr}");
    }
}

#[test]
fn cleared_starts_its_command_under_the_kept_variables_of_its_own_environment_alone() {
    let case = Case::new();
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let words = ["cleared", "--", "env"].map(OsStr::new);
    let lines = |variables: &[(&str, &OsStr)]| {
        let (code, stdout, stderr) = started(&case.0, variables, &words, Stdio::null());
        assert_eq!((code, stderr.as_str()), (Some(0), ""));
        stdout.lines().map(str::to_owned).collect::<BTreeSet<_>>()
    };
    let kept = [
        ("PATH", path.as_os_str()),
        ("HOME", OsStr::new("/home of the caller")),
        ("TMPDIR", case.0.as_os_str()),
        ("CC", OsStr::new("cc -pipe")),
        ("CFLAGS", OsStr::new("-O1 -g")),
        ("LDFLAGS", OsStr::new("")),
    ];
    let names: Vec<&str> = kept.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, KEPT);
    let beside = [
        ("BASH_ENV", "/startup.sh"),
        ("BASH_FUNC_cd%%", "() { echo elsewhere; }"),
        ("CXX", "false"),
        ("DESTDIR", "/elsewhere"),
        ("LC_ALL", "C"),
        ("MAKE", "false"),
        ("MAKEFLAGS", "libdir=/elsewhere"),
        ("PIP_CONFIG_FILE", "/etc/pip of the caller.conf"),
        ("PIP_INDEX_URL", "https://elsewhere.invalid/simple"),
        ("PKG_CONFIG_PATH", "/elsewhere"),
        ("prefix", "/elsewhere"),
    ];
    let mut variables = kept.to_vec();
    variables.extend(
        beside
            .iter()
            .map(|(name, value)| (*name, OsStr::new(*value))),
    );
    let line = |(name, value): &(&str, &OsStr)| format!("{name}={}", value.to_str().unwrap());
    assert_eq!(lines(&variables), kept.iter().map(line).collect());
    let two = [kept[0], kept[3]];
    let mut variables = two.to_vec();
    variables.extend(
        beside
            .iter()
            .map(|(name, value)| (*name, OsStr::new(*value))),
    );
    assert_eq!(lines(&variables), two.iter().map(line).collect());
}

/// A stand-in program of `bin` for the word `lookups`: it appends the names of its variables,
/// sorted and on one line, to the file `starts` beside `bin`, without the names a shell sets
/// for itself. It prints one line on standard output and one on standard error at every start,
/// ahead of its exit. It exits 1 for a start whose words hold `-DREFUSED` and, asked whether a
/// package exists, where a file `unknown` stands beside `bin`; every other start exits 0.
fn lookup_stand_in(bin: &Path, name: &str) {
    let text = "#!/bin/sh\ncat > /dev/null\n\
                echo a line of a probe on standard output\n\
                echo a line of a probe on standard error >&2\n\
                env | sed 's/=.*//' | grep -v -x -e OLDPWD -e PWD -e SHLVL -e _ | sort | tr '\\n' ' ' \
                >> \"$(dirname \"$0\")/../starts\"\n\
                echo >> \"$(dirname \"$0\")/../starts\"\n\
                case \" $* \" in *' -DREFUSED '*) exit 1 ;; esac\n\
                [ \"$1\" != --exists ] || [ ! -e \"$(dirname \"$0\")/../unknown\" ]\n";
    crate::stand_in::executable_private(&bin.join(name), text);
}

/// `lookups` starts each probe under the kept variables of its own environment alone, as
/// `cleared` starts its command: a variable of the caller outside that list reaches no probe,
/// and each of the six kept ones reaches every probe. The compiler stands under a name of its
/// own and `bin` holds no `cc`, so a word that dropped `CC` starts no compiler. Where each probe
/// exits 0 the word prints nothing at exit 0. Where each exits 1 it prints the failed probes
/// on standard output, each by its kind with its program, its exit status and what the program
/// printed on standard error, in the operands' order, parted by `; ` with no line
/// feed, at exit 1 and with nothing on standard error. A word that started its probes in its
/// own environment hands them `PKG_CONFIG_PATH` and the caller's functions. Each probe prints
/// a line on both of its streams. The line of its standard output shows in neither run, and
/// the line of its standard error shows in the entry of a probe that failed alone: a word that
/// handed its own standard output to a probe prints that line among the entries `build` reads,
/// and one that handed on its standard error prints the other there. The case compares the
/// variables' names and not their values.
#[test]
fn lookups_starts_each_probe_under_the_kept_variables_alone_and_names_what_the_host_lacks() {
    let case = Case::new();
    let bin = case.0.join("bin");
    fs::create_dir(&bin).unwrap();
    lookup_stand_in(&bin, "own-cc");
    lookup_stand_in(&bin, "pkg-config");
    let path = crate::rust_lane::led_by(&bin);
    let file = case.0.join("probe");
    let words = [
        OsStr::new("lookups"),
        file.as_os_str(),
        OsStr::new("one.h"),
        OsStr::new("sys/two.h"),
        OsStr::new("--libraries"),
        OsStr::new("three"),
        OsStr::new("--packages"),
        OsStr::new("four"),
    ];
    let beside = [
        ("BASH_ENV", "/startup.sh"),
        ("BASH_FUNC_cc%%", "() { echo elsewhere; }"),
        ("CPATH", "/elsewhere/include"),
        ("LIBRARY_PATH", "/elsewhere/lib"),
        ("PKG_CONFIG_PATH", "/elsewhere"),
    ];
    let run = |compiler: &str| {
        let mut variables = vec![
            ("PATH", path.as_os_str()),
            ("HOME", OsStr::new("/home of the caller")),
            ("TMPDIR", case.0.as_os_str()),
            ("CC", OsStr::new(compiler)),
            ("CFLAGS", OsStr::new("-O1")),
            ("LDFLAGS", OsStr::new("-L/elsewhere/lib")),
        ];
        variables.extend(
            beside
                .iter()
                .map(|(name, value)| (*name, OsStr::new(*value))),
        );
        started(&case.0, &variables, &words, Stdio::null())
    };
    assert_eq!(run("own-cc"), (Some(0), String::new(), String::new()));
    let starts = fs::read_to_string(case.0.join("starts")).unwrap();
    // Each start holds the six kept variables and no other of the caller.
    let kept = "CC CFLAGS HOME LDFLAGS PATH TMPDIR \n";
    assert_eq!(
        starts,
        kept.repeat(4),
        "three compiler probes and one package probe"
    );
    fs::write(case.0.join("unknown"), "").unwrap();
    let printed = "exited 1: a line of a probe on standard error)";
    let lacking = format!(
        "the header one.h (own-cc {printed}; the header sys/two.h (own-cc {printed}; the \
         library three (own-cc {printed}; the pkg-config metadata of four (pkg-config {printed}"
    );
    assert_eq!(run("own-cc -DREFUSED"), (Some(1), lacking, String::new()));
}

/// A probe that does not start has answered nothing, and the word says so in place of a list:
/// the search path holds a compiler that exits 1 for each probe and no `pkg-config`. The word
/// exits 1 with nothing on standard output, where a host that lacks a lookup has its names, and
/// with one line on standard error that names the program. `build` reads that pair as probes
/// that did not run. A word that read the failed start as a failed lookup prints five names.
#[test]
fn lookups_stops_at_a_probe_that_does_not_start_and_prints_no_name() {
    let case = Case::new();
    let bin = case.0.join("bin");
    fs::create_dir(&bin).unwrap();
    crate::stand_in::executable_private(&bin.join("cc"), "#!/bin/sh\nexit 1\n");
    let file = case.0.join("probe");
    let words = [
        OsStr::new("lookups"),
        file.as_os_str(),
        OsStr::new("one.h"),
        OsStr::new("--libraries"),
        OsStr::new("three"),
        OsStr::new("--packages"),
        OsStr::new("four"),
    ];
    let variables = [("PATH", bin.as_os_str())];
    let (code, stdout, stderr) = started(&case.0, &variables, &words, Stdio::null());
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    let opening = "native-install: the probe pkg-config does not start: ";
    assert!(
        stderr.starts_with(opening) && stderr.lines().count() == 1,
        "{stderr}"
    );
}

/// The command inherits the working directory of `cleared`. The first argument after `--` names
/// the command; the remaining arguments go to the command.
#[test]
fn cleared_gives_its_command_its_arguments_its_directory_its_streams_and_its_exit_code() {
    let case = Case::new();
    let root = &case.0;
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    fs::write(root.join("input"), "from the input\n").unwrap();
    let script = "cat; printf '%s|' \"$@\"; pwd -P; echo to the error stream >&2; exit 7";
    let words = [
        "cleared", "--", "sh", "-c", script, "sh", "a b", "", "--", "-x",
    ]
    .map(OsStr::new);
    let input = Stdio::from(fs::File::open(root.join("input")).unwrap());
    let ended = started(root, &[("PATH", path.as_os_str())], &words, input);
    let printed = format!("from the input\na b||--|-x|{}\n", root.display());
    let expected = (Some(7), printed, "to the error stream\n".to_owned());
    assert_eq!(ended, expected);
}

#[test]
fn cleared_exits_127_for_a_command_it_does_not_find_and_126_for_one_it_cannot_start() {
    let case = Case::new();
    let root = &case.0;
    let plain = root.join("plain");
    fs::write(&plain, "#!/bin/sh\n").unwrap();
    let bare = root.join("bare");
    crate::stand_in::executable(&bare, "exit 0\n");
    let absent = root.join("absent");
    let variables = [("PATH", root.as_os_str())];
    for (command, code, error) in [
        (
            absent.as_os_str(),
            127,
            "No such file or directory (os error 2)",
        ),
        (
            OsStr::new("absent"),
            127,
            "No such file or directory (os error 2)",
        ),
        (plain.as_os_str(), 126, "Permission denied (os error 13)"),
        (root.as_os_str(), 126, "Permission denied (os error 13)"),
        (OsStr::new("bare"), 126, "Exec format error (os error 8)"),
    ] {
        let words = [OsStr::new("cleared"), OsStr::new("--"), command];
        let ended = started(root, &variables, &words, Stdio::null());
        let shown = Path::new(command).display();
        let line = format!("native-install: {shown} cannot be started: {error}\n");
        assert_eq!(ended, (Some(code), String::new(), line));
    }
}

#[test]
fn cleared_starts_its_command_with_sigpipe_at_its_default_action() {
    let case = Case::new();
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let words = ["cleared", "--", "cat", "/proc/self/status"].map(OsStr::new);
    let variables = [("PATH", path.as_os_str())];
    let (code, stdout, stderr) = started(&case.0, &variables, &words, Stdio::null());
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    let ignored = stdout
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .expect("the status of a process names its ignored signals");
    let ignored = u64::from_str_radix(ignored.trim(), 16).expect("the mask is hexadecimal");
    assert_eq!(
        ignored & (1 << (libc::SIGPIPE - 1)),
        0,
        "SigIgn: {ignored:#x}"
    );
}

/// `started_as` starts the binary as [`started`] does with standard input from `/dev/null`, behind
/// `before`, which runs in the child ahead of the binary's `execve`.
fn started_as(
    directory: &Path,
    words: &[&OsStr],
    before: fn() -> std::io::Result<()>,
) -> (Option<i32>, String, String) {
    waitable().expect("SIGCHLD keeps a child's status");
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let mut command = Command::new(BINARY);
    command
        .arg(top())
        .arg("native-install")
        .args(words)
        .current_dir(directory)
        .env_clear()
        .env("PATH", path)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: `before` calls `signal` or `close` alone, each async-signal-safe, between `fork`
    // and `execve` in the child.
    unsafe {
        command.pre_exec(before);
    }
    let output = bounded_started(command.spawn().expect("the binary starts"), LIMIT);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the run writes UTF-8");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

/// The tool installs a SIGXFSZ handler for its own writes, and `execve` resets a caught signal
/// to its default action. `cleared` starts its command ahead of that handler, so a command whose
/// caller ignores SIGXFSZ starts with the signal ignored.
#[test]
fn cleared_starts_its_command_with_the_sigxfsz_action_its_caller_ignores() {
    fn ignored() -> std::io::Result<()> {
        // SAFETY: `signal` with `SIG_IGN` installs no handler and is async-signal-safe.
        match unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) } {
            libc::SIG_ERR => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
    let case = Case::new();
    let words = ["cleared", "--", "cat", "/proc/self/status"].map(OsStr::new);
    let (code, stdout, stderr) = started_as(&case.0, &words, ignored);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    let mask = stdout
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .expect("the status of a process names its ignored signals");
    let mask = u64::from_str_radix(mask.trim(), 16).expect("the mask is hexadecimal");
    assert_ne!(
        mask & (1 << (libc::SIGXFSZ - 1)),
        0,
        "the command lost the ignored SIGXFSZ of the tool's caller: SigIgn {mask:#x}"
    );
}

/// `lookups` reads each probe's answer from its exit status, and the kernel keeps the status of
/// no child of a process that ignores SIGCHLD. Started with that signal ignored, the word
/// refuses with one line at exit 1 and nothing on standard output, ahead of its first probe,
/// and `build` reads that pair as probes that did not run. The header is one no host holds: a
/// word without the refusal starts the host's compiler and prints the header's name there at
/// the same exit status.
#[test]
fn lookups_refuses_a_start_whose_sigchld_is_ignored_and_prints_no_name() {
    fn ignored() -> std::io::Result<()> {
        // SAFETY: `signal` with `SIG_IGN` installs no handler and is async-signal-safe.
        match unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) } {
            libc::SIG_ERR => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
    let case = Case::new();
    let file = case.0.join("probe");
    let words = [
        OsStr::new("lookups"),
        file.as_os_str(),
        OsStr::new("a-header-of-no-host.h"),
        OsStr::new("--libraries"),
        OsStr::new("--packages"),
    ];
    let (code, stdout, stderr) = started_as(&case.0, &words, ignored);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(
        stderr.starts_with("native-install: ")
            && stderr.contains("SIGCHLD")
            && stderr.lines().count() == 1,
        "{stderr}"
    );
}

/// The runtime of the tool's process opens `/dev/null` at each of the descriptors 0, 1 and 2 it
/// finds closed at its start, so a standard input the caller closed reaches the command of
/// `cleared` open on that file.
#[test]
fn cleared_gives_its_command_dev_null_at_a_standard_stream_its_caller_closed() {
    fn closed() -> std::io::Result<()> {
        // SAFETY: `close` is async-signal-safe, and descriptor 0 is the child's own.
        match unsafe { libc::close(0) } {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        }
    }
    let case = Case::new();
    let words = ["cleared", "--", "readlink", "/proc/self/fd/0"].map(OsStr::new);
    let ended = started_as(&case.0, &words, closed);
    assert_eq!(ended, (Some(0), "/dev/null\n".to_owned(), String::new()));
}

/// `scratch` judges the directory `mktemp -d` uses under the tool's own `TMPDIR`. It prints
/// nothing at exit 0 for a directory of the user's own that only the user writes, and one line at
/// exit 1 for the same directory once its group can write it without the sticky bit.
#[test]
fn scratch_admits_a_private_tmpdir_and_refuses_one_its_group_can_write_with_one_line_at_exit_1() {
    let case = Case::new();
    let scratch = case.0.join("scratch");
    fs::create_dir(&scratch).unwrap();
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let variables = [("PATH", path.as_os_str()), ("TMPDIR", scratch.as_os_str())];
    let words = [OsStr::new("scratch")];
    let judged = |mode: u32| {
        fs::set_permissions(&scratch, fs::Permissions::from_mode(mode)).unwrap();
        started(&case.0, &variables, &words, Stdio::null())
    };
    let line = format!(
        "native-install: the scratch directory {} is writable by its group or by other users \
         and has no sticky bit; set TMPDIR to a directory that you own and only you can write\n",
        scratch.display()
    );
    assert_eq!(judged(0o700), (Some(0), String::new(), String::new()));
    assert_eq!(judged(0o775), (Some(1), String::new(), line));
    assert_eq!(judged(0o1775), (Some(0), String::new(), String::new()));
    assert!(fs::read_dir(&scratch).unwrap().next().is_none());
}

/// A process in a user and mount namespace of its own, whose view alone holds a tmpfs with one
/// entry over the directory it was started for. Dropping it kills and reaps the process.
struct Guest(Child);

impl Guest {
    /// `over` returns `None` where the system gives this user no such namespace or no mount in it.
    fn over(directory: &Path) -> Option<Self> {
        let script =
            "mount -t tmpfs tmpfs \"$1\" && : > \"$1/entry\" && echo ready && exec sleep 60";
        let mut child = Command::new("unshare")
            .args([
                "--user",
                "--map-root-user",
                "--mount",
                "sh",
                "-c",
                script,
                "sh",
            ])
            .arg(directory)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let output = child.stdout.take();
        let guest = Guest(child);
        let mut line = String::new();
        let read = BufReader::new(output?).read_line(&mut line);
        (read.is_ok() && line == "ready\n").then_some(guest)
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The kernel follows a link of procfs into its target's view of the file system, while the link's
/// text names a path of the caller's view. Through `/proc/<pid>/root` of a process whose view holds
/// another directory at one path, a PREFIX names that process's directory and resolves by its text
/// to the caller's, so the word refuses it for an existing PREFIX and for the parent of an absent one.
#[test]
fn prefix_refuses_a_spelling_that_the_kernel_resolves_to_another_directory_than_its_text() {
    let case = Case::new();
    let root = &case.0;
    if !listed(root) {
        eprintln!("skipped: the scratch root holds a byte outside the list");
        return;
    }
    let directory = root.join("directory");
    fs::create_dir(&directory).unwrap();
    let Some(guest) = Guest::over(&directory) else {
        eprintln!("skipped: this user starts no process with a mount namespace of its own");
        return;
    };
    let through = format!("/proc/{}/root{}", guest.0.id(), directory.display());
    for spelled in [PathBuf::from(&through), Path::new(&through).join("absent")] {
        let (code, stdout, stderr) = ran(&[OsStr::new("prefix"), spelled.as_os_str()]);
        let shown = spelled.display();
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{shown}: {stderr}");
        let line = format!("native-install: {shown} names another directory than ");
        assert!(stderr.starts_with(&line), "{stderr}");
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
    }
    assert!(fs::read_dir(&directory).unwrap().next().is_none());
}

/// Procfs resolves `self/cwd` and `self/root` for the accessing process at every mount point.
#[test]
fn prefix_refuses_a_spelling_through_a_procfs_under_another_mount_point() {
    let case = Case::new();
    let root = &case.0;
    if !listed(root) {
        eprintln!("skipped: the scratch root holds a byte outside the list");
        return;
    }
    let (view, empty) = (root.join("view"), root.join("empty"));
    for directory in [&view, &empty] {
        fs::create_dir(directory).unwrap();
    }
    let script = "mount --rbind /proc \"$1\" || exit 77; cd \"$2\" && exec \"$3\" \"$4\" \
                  native-install prefix \"$5\"";
    let judged = |spelled: &Path| {
        let mut command = Command::new("unshare");
        command
            .args([
                "--user",
                "--map-root-user",
                "--mount",
                "sh",
                "-c",
                script,
                "sh",
            ])
            .args([&view, &empty, Path::new(BINARY), top(), spelled])
            .stdin(Stdio::null());
        let output = bounded(command, LIMIT);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes UTF-8");
        (
            output.status.code(),
            text(output.stdout),
            text(output.stderr),
        )
    };
    let through = format!("{}/self/root{}", view.display(), empty.display());
    for spelled in [view.join("self/cwd/absent"), PathBuf::from(through)] {
        let (code, stdout, stderr) = judged(&spelled);
        // The shell exits 77 where its mount fails, and `unshare` names itself where the system
        // gives this user no namespace. Every other ending is the tool's own.
        if code == Some(77) || stderr.starts_with("unshare: ") {
            eprintln!("skipped: this user mounts no procfs in a namespace of its own: {stderr}");
            return;
        }
        let line = format!(
            "native-install: {} passes through {}, a name the kernel resolves for each process \
             on its own; name PREFIX by a path every process of the build resolves alike\n",
            spelled.display(),
            view.display()
        );
        assert_eq!(
            (code, stdout.as_str(), stderr.as_str()),
            (Some(1), "", &*line)
        );
    }
    assert!(fs::read_dir(&empty).unwrap().next().is_none());
}
