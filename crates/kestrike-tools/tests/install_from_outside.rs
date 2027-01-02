//! The native installer from outside: these cases run the real `native/header-digest.sh` and the real
//! `native/install.sh record` of `crates/spdk-sys` over stand-in installs and judge what the scripts
//! print, write and exit with.
//!
//! Every fixture is made by the case. A stand-in install holds made headers. Each header that
//! `native/bindings.h` includes is empty, but where a case writes bytes into one and says so.
//! Beside them stand `rte_config.h`, which is one line that pulls in `rte_build_config.h`, and
//! `rte_build_config.h`, which holds the machine, one define that a case changes and the install's
//! prefix on the line the installed header names it on. An install for `record` also holds
//! `spdk/config.h` of one setting, two archives of one compiled object, its metadata, its build
//! inputs and its build record. The build inputs are the rows of the command block under
//! "Prerequisite install" in the crate's `src/lib.rs`. The build record is the `Source` line of
//! the two commits that the same file names as the pinned install, and what the copy's `measure`
//! prints for the install. The install record is one the case writes in the generator's form, with
//! no lineage. Every digest a case expects is one the digest script prints in its call without
//! `--prefixes`, for headers whose bytes the case wrote, so no case states a digest of its own.
//!
//! `record` writes the install record it selects. The cases that start it therefore run a copy of
//! the crate's `native` directory in a scratch tree, and no case writes a file of the checkout. The
//! copy's launcher starts the tools binary that Cargo built for this test, and a stand-in
//! `pkg-config` answers `record`'s queries from files of the install it is asked about. Both are
//! written through the tests' `stand_in`, since a file the test process wrote can be busy at its
//! start; that writer starts `/bin/sh` itself and waits for it under a limit of its own.
//!
//! The two scripts start as commands of a lane of the native lane's tests, `rust_lane::Lane`, one
//! lane for each start. The lane gives the command the environment of that lane's cases: the test
//! process's own, with the Bash controls and the caller's exported functions taken out and the
//! lane's names set, its marker among them. Of those names a case sets two anew for both scripts:
//! `TMPDIR`, and `PATH`, which is the test process's own, led for `install.sh` by the directory of
//! the stand-in `pkg-config`. Where the lane drops, at the start's end, it ends each process that
//! still carries the marker; a process that was started with an emptied environment carries none.
//! Every start, the scripts' and those of `cp`, `cc`, `ar` and `uname`, runs by the tests' shared
//! runner, `restart::bounded`, which ends a program's process group at `rust_lane::LIMIT` and
//! bounds the bytes it keeps of the two streams, and has `TMPDIR` on a directory of the case that
//! only its owner can use. A lane's command goes out by that runner and not by `Lane::run`, which
//! panics on a stream that is no UTF-8 and names no script there: here such a start fails by a
//! hold of its case, which names the call. `install.sh` runs under `timeout`, `setsid` and
//! `setpriv`: its shell has a session of its own and gets `SIGTERM` ahead of the runner's limit,
//! where the runner stops `timeout` and where the test process goes. What follows the signal
//! differs by the word the case starts. Under `record` the script has set a trap, which ends its
//! job. Under `measure` it sets none and runs the word in a subshell: the shell that gets the
//! signal ends, and the subshell runs on, with what it started, and holds the start's streams.
//! Where that hangs, the case fails at the runner's limit, by the runner's line. No case holds a
//! start to leaving no process: a script that answers rightly and leaves one passes, and the
//! lane ends the process where it carries the marker.
//!
//! Each case of `record` plays what an operator does, in directories the case makes fresh, and
//! holds the script's words, its status and the whole record by their bytes: of an install that
//! is taken the status and the record, of one that is turned down the status, the last line and
//! the record. A case lays each file it writes under a held parent, the two stand-in programs
//! apart. It reads a file that a script may have written by the tests' bounded reader, which
//! takes a regular file and follows no link at the last name of the directory it holds and none
//! on the path beneath it; of the names above that directory the reader holds nothing.
//!
//! The five cases of the digest script change these bytes of an install's headers, and the digest
//! is held to move with each: the install's prefix on its line of `rte_build_config.h` and in the
//! quoted leads a case writes into that header and into `rte_eal.h`, the define `RTE_MAX_LCORE`,
//! one byte of `rte_eal.h` that belongs to no prefix, and one byte of a comment's line in
//! `rte_build_config.h`. No case reads the digest's set of headers by another road: a header that
//! the script leaves out of its digest in the call with `--prefixes` and in the call without is
//! found by none. The digest script takes a `cc` that is GCC.
#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use crate::paths::tests::{Scratch, private_dir};
use crate::restart::{bounded, shell_word};
use crate::rust_lane::tree::{EVIDENCE_LIMIT, Tree as Held};
use crate::rust_lane::{LIMIT, Lane, led_by, own_path};
use crate::scratch_support::scratch_root;
use crate::stand_in::executable;

/// The install headers that `native/bindings.h` names. On a host whose own include path holds no
/// install, the digest script's compiler reports each one that a stand-in install lacks.
const HEADERS: [&str; 17] = [
    "rte_bus.h",
    "rte_eal.h",
    "rte_errno.h",
    "rte_ethdev.h",
    "rte_ether.h",
    "rte_ip4.h",
    "rte_lcore.h",
    "rte_mbuf.h",
    "rte_memory.h",
    "rte_mempool.h",
    "rte_timer.h",
    "rte_udp.h",
    "rte_version.h",
    "rte_vfio.h",
    "spdk/env.h",
    "spdk/nvme.h",
    "spdk/nvme_spec.h",
];

/// The stand-in `pkg-config`. The tool's word `answer` starts it with `PKG_CONFIG_PATH` set to the
/// metadata directory of the install `record` was given, which holds one file for each query.
const PKG_CONFIG: &str = r#"#!/bin/bash
case "$#:$*" in
  '4:--cflags libdpdk spdk_nvme spdk_env_dpdk') exec cat "$PKG_CONFIG_PATH/cflags" ;;
  '2:--variable=includedir libdpdk') exec cat "$PKG_CONFIG_PATH/includedir" ;;
  '2:--variable=prefix libdpdk') exec cat "$PKG_CONFIG_PATH/prefix" ;;
  '3:--static --libs libdpdk') exec cat "$PKG_CONFIG_PATH/libs" ;;
esac
echo "the stand-in pkg-config holds no answer for its $# arguments: $*" >&2
exit 1
"#;

/// The time `install.sh` has, ten seconds inside the shared runner's limit. At its end `timeout`
/// sends the script's shell `SIGTERM`. Under `record` the script has set a trap, which then ends
/// the process group of its job, a group that the runner's `SIGKILL` of the first group does not
/// reach; the trap waits some five seconds for the job's end ahead of its own `SIGKILL`, so the
/// ten seconds hold it. Under `measure` the script sets no trap and runs the word in a subshell:
/// the shell that gets the signal ends, and the subshell, with what it started, stays until it
/// ends by itself or until the runner's limit and the lane's drop.
const INSIDE: Duration = LIMIT.saturating_sub(Duration::from_secs(10));

/// A directory of one case under the cases' scratch root, which the helper removes when it drops.
/// It holds the directory `tmp`, the `TMPDIR` of each program the case starts, which is made here
/// with mode 0700 whatever the process's file mode creation mask is: the tool behind `record`
/// refuses a scratch directory that its group or other users can write.
fn case_scratch() -> Scratch {
    let scratch = Scratch::within(scratch_root(), "install-outside");
    private_dir(&scratch.0.join("tmp")).expect("the case's temporary directory is made");
    scratch
}

/// The checkout's `crates/spdk-sys`.
fn spdk_sys() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../spdk-sys")
}

/// A path as the text a script's argument, a header or a record holds.
fn shown(path: &Path) -> &str {
    path.to_str().expect("the path is UTF-8")
}

/// The path of `path` beneath the cases' scratch root, with that root held. Every file and
/// directory a case makes stands under its scratch directory, which stands under that root.
fn beneath(path: &Path) -> (Held, PathBuf) {
    let root = scratch_root()
        .canonicalize()
        .expect("the cases' scratch root resolves");
    let beneath = path
        .strip_prefix(&root)
        .unwrap_or_else(|_| panic!("{} stands under no case's directory", path.display()));
    let held = Held::hold(&root).unwrap_or_else(|error| panic!("{}: {error}", root.display()));
    (held, beneath.to_path_buf())
}

/// Makes the directory `path`, which has to be fresh. The directories above it are entered or
/// made, with no link followed beneath the cases' scratch root. Its own name is made with mode
/// 0700, and a name that stands there fails the case: the directory is made and not entered.
fn directory(path: &Path) {
    let (held, beneath) = beneath(path);
    let made = held
        .parent(&beneath, true)
        .and_then(|(parent, name)| parent.make_directory(name.as_os_str()));
    if let Err(error) = made {
        panic!("making the directory {}: {error}", path.display());
    }
}

/// Writes `bytes` to the file `path` and makes the directories above it. A script of the case may
/// have run ahead of the call, so the file is made or replaced under its held parent: no link is
/// followed beneath the cases' scratch root, a file that stands there is removed and made anew,
/// and an entry that is no regular file, a FIFO among them, is refused and not opened.
fn write(path: &Path, bytes: impl AsRef<[u8]>) {
    let (held, beneath) = beneath(path);
    let laid = held
        .parent(&beneath, true)
        .and_then(|(parent, name)| parent.replace(&name, bytes.as_ref()));
    if let Err(error) = laid {
        panic!("writing {}: {error}", path.display());
    }
}

/// What a program wrote on standard error, for a failure's message. The bytes need not be UTF-8.
fn said(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The bytes of `file` under `directory`, a file that a script wrote or may have written: read by
/// the tests' bounded reader, which takes a regular file of [`EVIDENCE_LIMIT`] bytes at the most.
/// It follows no link at the last name of `directory` and none beneath it; the names above
/// `directory` resolve as the kernel resolves them.
#[track_caller]
fn written(directory: &Path, file: &str) -> Vec<u8> {
    Held::hold(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .bytes(Path::new(file), EVIDENCE_LIMIT)
}

/// Holds the bytes `found` to `asked`, and shows both as text where they differ.
#[track_caller]
fn same(found: &[u8], asked: &[u8], what: &str) {
    assert!(
        found == asked,
        "{what}\n found: {:?}\n asked: {:?}",
        String::from_utf8_lossy(found),
        String::from_utf8_lossy(asked)
    );
}

/// A start of the program `name` for a case, one of `cp`, `cc`, `ar` and `uname`. Its `TMPDIR` is
/// the directory `tmp` of the case's scratch, whatever the test process's own `TMPDIR` names.
fn program(name: &str, scratch: &Scratch) -> Command {
    let mut command = Command::new(name);
    command.env("TMPDIR", scratch.0.join("tmp"));
    command
}

/// The machine as `uname -m` prints it, by which `install.sh` names the record it selects.
fn machine(scratch: &Scratch) -> String {
    let mut command = program("uname", scratch);
    command.arg("-m");
    let output = bounded(command, LIMIT);
    assert!(output.status.success(), "uname -m fails: {}", said(&output));
    let printed = String::from_utf8(output.stdout).expect("uname -m prints UTF-8");
    printed.trim_end_matches('\n').to_owned()
}

/// An include root as the one word that an install's flags and a record's target line hold behind
/// `-I`. A premise of the fixtures: the include root holds no white space, at which `pkg-config`'s
/// answer and the target line are parted into words.
fn include_word(root: &Path) -> &str {
    let word = shown(root);
    assert!(
        !word.contains(char::is_whitespace),
        "premise: the include root {word:?} holds no white space"
    );
    word
}

/// The digest that the checkout's `native/header-digest.sh` prints for the headers under `root`: of
/// their raw bytes, or with `prefixes`, the install's and the record's, ahead of the include root.
/// The command is a lane's, which ends each process of the start where it drops, at the call's
/// end; its `PATH` is the test process's own.
fn digest(scratch: &Scratch, root: &Path, prefixes: Option<(&Path, &Path)>) -> String {
    let lane = Lane::new();
    let mut command = lane.command("bash");
    command
        .env("TMPDIR", scratch.0.join("tmp"))
        .env("PATH", own_path());
    command.arg(spdk_sys().join("native/header-digest.sh"));
    if let Some((install, record)) = prefixes {
        command.arg("--prefixes").arg(install).arg(record);
    }
    command
        .arg(root)
        .arg(format!("-I{}", shown(root)))
        .args(["-include", "rte_config.h"]);
    let call = format!("{command:?}");
    let output = bounded(command, LIMIT);
    assert!(
        output.status.success(),
        "{call} is refused: {}",
        said(&output)
    );
    let printed = String::from_utf8_lossy(&output.stdout);
    let digest = printed.trim_end_matches('\n');
    assert!(
        digest.len() == 64
            && digest
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
        "{call} prints {printed:?}, which is no SHA-256 in lower-case digits"
    );
    digest.to_owned()
}

/// The stand-in `rte_build_config.h` of an install at `prefix`: the machine, which `measure` reads,
/// a define that a case changes, and the line on which the installed header names the prefix.
fn build_config(prefix: &Path, lcores: u32) -> String {
    format!(
        "#define RTE_MACHINE \"stand-in\"\n#define RTE_MAX_LCORE {lcores}\n#define RTE_EAL_PMD_PATH \
         \"{}/lib/dpdk/pmds-25.0\"\n",
        shown(prefix)
    )
}

/// Writes a stand-in install's headers under `root`: each of [`HEADERS`] empty, an `rte_config.h`
/// that pulls in `rte_build_config.h`, and each header of `texts` with its bytes.
fn headers(root: &Path, texts: &[(&str, &str)]) {
    directory(root);
    for name in HEADERS {
        write(&root.join(name), "");
    }
    write(
        &root.join("rte_config.h"),
        "#include \"rte_build_config.h\"\n",
    );
    for (name, text) in texts {
        write(&root.join(name), text);
    }
}

/// Writes under `root` the headers that a stand-in install for `record` holds: those of [`headers`]
/// with the `rte_build_config.h` of an install at `prefix` and a `spdk/config.h` of one setting.
fn install_headers(root: &Path, prefix: &Path, lcores: u32) {
    let config = build_config(prefix, lcores);
    let settings = "#define SPDK_CONFIG_STAND_IN 1\n";
    headers(
        root,
        &[("rte_build_config.h", &config), ("spdk/config.h", settings)],
    );
}

/// The stand-in install by itself, with no script started. [`HEADERS`] is the list of the headers
/// that `native/bindings.h` includes from an install, so the case holds the list to that file. The
/// names under a fixture's include root are those headers, `rte_config.h` and the header the case
/// gave bytes to, and no other. Each listed header is empty, `rte_config.h` is its one include
/// line, and the header the case gave bytes to holds them.
#[test]
fn a_stand_in_install_holds_the_headers_the_bindings_name_with_the_bytes_the_case_wrote() {
    let scratch = case_scratch();
    let prefix = scratch.0.join("first");
    let root = prefix.join("include");
    let config = build_config(&prefix, 128);
    headers(&root, &[("rte_build_config.h", &config)]);

    let bindings = fs::read_to_string(spdk_sys().join("native/bindings.h"))
        .expect("the bindings' header reads");
    let mut included = Vec::new();
    let includes = bindings
        .lines()
        .filter(|line| line.trim_start().starts_with('#') && line.contains("include"));
    for line in includes {
        let install = line.strip_prefix("#include <");
        let beside = line.strip_prefix("#include \"");
        match (
            install.and_then(|name| name.strip_suffix('>')),
            beside.and_then(|name| name.strip_suffix('"')),
        ) {
            (Some(name), _) => included.push(name),
            // A file in quotes is one of the crate's own, which stands beside `bindings.h`.
            (None, Some(name)) if spdk_sys().join("native").join(name).is_file() => {}
            _ => panic!("native/bindings.h includes by a line this case cannot read: {line}"),
        }
    }
    included.sort_unstable();
    let mut listed = HEADERS.to_vec();
    listed.sort_unstable();
    assert_eq!(
        listed, included,
        "HEADERS is the list that native/bindings.h includes from an install"
    );

    let mut found = Vec::new();
    let mut directories = vec![root.clone()];
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(&directory).expect("a directory of the fixture lists") {
            let path = entry.expect("an entry of the fixture reads").path();
            if path.is_dir() {
                directories.push(path);
            } else {
                let name = path
                    .strip_prefix(&root)
                    .expect("the entry stands under the include root");
                let bytes = fs::read(&path).expect("a header of the fixture reads");
                found.push((shown(name).to_owned(), bytes));
            }
        }
    }
    found.sort();
    let mut asked: Vec<(String, Vec<u8>)> = HEADERS
        .iter()
        .map(|name| ((*name).to_owned(), Vec::new()))
        .collect();
    asked.push((
        "rte_config.h".to_owned(),
        b"#include \"rte_build_config.h\"\n".to_vec(),
    ));
    asked.push(("rte_build_config.h".to_owned(), config.into_bytes()));
    asked.sort();
    assert_eq!(
        found, asked,
        "the fixture holds the listed headers, each empty, and the two the case gave bytes to"
    );
}

/// Two installs that differ in their prefix alone have one header digest: the second, taken with the
/// first's prefix as the record's, digests as the first does in the call without `--prefixes`. Their
/// raw bytes digest otherwise, which refuses the second where a caller compares raw digests.
#[test]
fn two_installs_that_differ_in_their_prefix_alone_have_one_header_digest() {
    let scratch = case_scratch();
    let (first, second) = (scratch.0.join("first"), scratch.0.join("second"));
    for prefix in [&first, &second] {
        let config = build_config(prefix, 128);
        headers(&prefix.join("include"), &[("rte_build_config.h", &config)]);
    }
    let recorded = digest(&scratch, &first.join("include"), None);
    assert_ne!(
        digest(&scratch, &second.join("include"), None),
        recorded,
        "premise: the raw bytes of the two installs name two prefixes"
    );
    assert_eq!(
        digest(&scratch, &second.join("include"), Some((&second, &first))),
        recorded
    );
}

/// An install at its record's own prefix digests as its raw bytes do: the call with two equal
/// prefixes and the call without `--prefixes` print one value.
#[test]
fn an_install_at_its_record_s_prefix_digests_as_in_the_call_without_prefixes() {
    let scratch = case_scratch();
    let first = scratch.0.join("first");
    let config = build_config(&first, 128);
    headers(&first.join("include"), &[("rte_build_config.h", &config)]);
    assert_eq!(
        digest(&scratch, &first.join("include"), Some((&first, &first))),
        digest(&scratch, &first.join("include"), None)
    );
}

/// An install that differs from the record's in one further define keeps another digest, and the
/// define alone gives it. With its prefix replaced by the record's, the third install digests as the
/// raw bytes of its twin do, which holds the record's prefix and the changed define, and the twin
/// digests otherwise than the first install. A digest that leaves the third install's prefix in
/// place differs from the twin's.
#[test]
fn an_install_with_one_further_define_changed_digests_otherwise() {
    let scratch = case_scratch();
    let (first, third, twin) = (
        scratch.0.join("first"),
        scratch.0.join("third"),
        scratch.0.join("twin"),
    );
    for (install, prefix, lcores) in [
        (&first, &first, 128),
        (&third, &third, 256),
        (&twin, &first, 256),
    ] {
        let config = build_config(prefix, lcores);
        headers(&install.join("include"), &[("rte_build_config.h", &config)]);
    }
    let changed = digest(&scratch, &twin.join("include"), None);
    assert_ne!(
        changed,
        digest(&scratch, &first.join("include"), None),
        "the changed define gives the twin another digest than the first install's"
    );
    assert_eq!(
        digest(&scratch, &third.join("include"), Some((&third, &first))),
        changed,
        "the third install, with its prefix replaced by the first's, digests as its twin does"
    );
}

/// A prefix that holds `.` and `+` is replaced as literal bytes, as the install's prefix and as the
/// record's. Read as a pattern, `a.b+c` names `aXb+c` where `+` is a byte and `aXbbc` where `+`
/// repeats, and then not itself; a header of each install holds both names as quoted leads, and they
/// stay as they are.
#[test]
fn a_prefix_that_holds_a_dot_and_a_plus_is_replaced_as_literal_bytes() {
    let scratch = case_scratch();
    let (plain, dotted) = (scratch.0.join("plain"), scratch.0.join("a.b+c"));
    for prefix in [&plain, &dotted] {
        let config = format!(
            "{}#define STAND_IN_BYTE \"{}/lib\"\n#define STAND_IN_REPEAT \"{}/lib\"\n",
            build_config(prefix, 128),
            shown(&scratch.0.join("aXb+c")),
            shown(&scratch.0.join("aXbbc"))
        );
        headers(&prefix.join("include"), &[("rte_build_config.h", &config)]);
    }
    assert_eq!(
        digest(&scratch, &dotted.join("include"), Some((&dotted, &plain))),
        digest(&scratch, &plain.join("include"), None)
    );
    assert_eq!(
        digest(&scratch, &plain.join("include"), Some((&plain, &dotted))),
        digest(&scratch, &dotted.join("include"), None)
    );
}

/// Every quoted lead of a path at the install's prefix is replaced, in each header and in a comment
/// as in a define, and no other byte: the bare prefix in a comment, outside quotes, as a whole
/// quoted word and as the lead of a longer name stays. The headers under `first` are those under
/// `second` with each quoted lead rewritten where the case writes them, the comment's among them,
/// and every other place names `second` in both.
///
/// Each header's bytes count, a comment's among them. One byte that belongs to no prefix, changed in
/// `rte_eal.h` alone, gives another digest, and so does one byte of the comment's line, each in the
/// call with `--prefixes` and in the call without.
#[test]
fn every_quoted_lead_of_the_prefix_is_replaced_and_no_other_byte() {
    let scratch = case_scratch();
    let (first, second) = (scratch.0.join("first"), scratch.0.join("second"));
    // The bytes of `rte_build_config.h` and of `rte_eal.h` whose quoted leads name `lead`.
    let texts = |lead: &Path| {
        let config = format!(
            "{config}#define STAND_IN_TWICE \"{lead}/a\" \"{lead}/b\"\n\
             /* installed under {bare}/lib, as \"{lead}/lib\" */\n\
             #define STAND_IN_BARE {bare}/lib\n#define STAND_IN_WHOLE \"{bare}\"\n\
             #define STAND_IN_LONGER \"{bare}-other/lib\"\n",
            config = build_config(lead, 128),
            lead = shown(lead),
            bare = shown(&second)
        );
        let share = format!("#define STAND_IN_SHARE \"{}/share\"\n", shown(lead));
        (config, share)
    };
    for lead in [&first, &second] {
        let (config, share) = texts(lead);
        headers(
            &lead.join("include"),
            &[("rte_build_config.h", &config), ("rte_eal.h", &share)],
        );
    }
    let root = second.join("include");
    let both = || {
        (
            digest(&scratch, &root, Some((&second, &first))),
            digest(&scratch, &root, None),
        )
    };
    let (replaced, raw) = both();
    assert_eq!(replaced, digest(&scratch, &first.join("include"), None));

    let (config, share) = texts(&second);
    for (name, written, changed) in [
        (
            "rte_eal.h",
            &share,
            share.replacen("STAND_IN_SHARE", "STAND_IN_SHARD", 1),
        ),
        (
            "rte_build_config.h",
            &config,
            config.replacen("/* installed", "/* Installed", 1),
        ),
    ] {
        write(&root.join(name), changed);
        let (other_replaced, other_raw) = both();
        assert_ne!(
            other_replaced, replaced,
            "one byte changed in {name} gives another digest in the call with --prefixes"
        );
        assert_ne!(
            other_raw, raw,
            "one byte changed in {name} gives another digest in the call without --prefixes"
        );
        write(&root.join(name), written);
    }
}

/// The lines that `record` requires of an install's `build-inputs.txt`: one for each configure
/// option but the prefix and one for each make variable of the command block under the heading
/// "Prerequisite install" in the crate's `src/lib.rs`. The section ends at the next heading of its
/// rank. The block is the section's first fence, read by lines: the first line of the section that
/// opens a fence opens it with the word `text`, and the block closes at the next line that is the
/// bare fence. It gives a `./configure` row and a `make` row.
///
/// A command is read as a shell reads it, but for the comment's layout, which is held: a line
/// that ends in a backslash goes on in the next line, and of that line the marker, its one
/// separating blank and an indentation of two blanks belong to the comment and not to the command.
/// A line that goes on a row with another indentation fails the case, and so does a last line
/// that ends in a backslash. White space parts two arguments outside double quotes, and between
/// two quotes every byte is the argument's, so a make variable's value keeps its own spaces.
fn build_inputs() -> String {
    let root = fs::read_to_string(spdk_sys().join("src/lib.rs")).expect("the crate's root reads");
    let lines: Vec<&str> = root.lines().collect();
    let heading = lines
        .iter()
        .position(|line| *line == "//! # Prerequisite install")
        .expect("the crate's root holds the heading \"Prerequisite install\"");
    let section: Vec<&str> = lines[heading + 1..]
        .iter()
        .copied()
        .take_while(|line| !line.starts_with("//! # "))
        .collect();
    let opens = section
        .iter()
        .position(|line| line.starts_with("//! ```"))
        .expect("a command block stands under the heading");
    assert_eq!(
        section[opens], "//! ```text",
        "the first fence under the heading opens a block of `text`"
    );
    let closes = section[opens + 1..]
        .iter()
        .position(|line| *line == "//! ```")
        .expect("the command block has a closing line");
    let block = &section[opens + 1..opens + 1 + closes];
    let mut commands: Vec<String> = Vec::new();
    let mut goes_on = false;
    for line in block {
        // The doc comment's marker and its one separating blank go. A line that goes on a row
        // stands indented by two blanks, which are the block's own and go as well; every other
        // byte of a row stays, a blank inside a quoted value among them.
        let text = line
            .strip_prefix("//!")
            .expect("a line of the block opens with the comment's marker");
        let text = text.strip_prefix(' ').unwrap_or(text);
        let text = match text.strip_prefix("  ") {
            Some(rest) if goes_on && !rest.starts_with(char::is_whitespace) => rest,
            _ if goes_on => {
                panic!("a line that goes on a row is not indented by two blanks: {line}")
            }
            _ => text,
        };
        let (text, next) = match text.strip_suffix('\\') {
            Some(head) => (head, true),
            None => (text, false),
        };
        match commands.last_mut() {
            Some(command) if goes_on => command.push_str(text),
            _ => commands.push(text.to_owned()),
        }
        goes_on = next;
    }
    assert!(
        !goes_on,
        "the last row of the command block goes on behind the block: {}",
        block.join("\n")
    );
    let mut inputs = String::new();
    for command in &commands {
        match words(command).split_first() {
            Some((program, options)) if program == "./configure" => {
                for option in options {
                    if !option.starts_with("--prefix=") {
                        inputs.push_str(&format!("configure {option}\n"));
                    }
                }
            }
            Some((program, variables)) if program == "make" => {
                for variable in variables {
                    inputs.push_str(&format!("make {variable}\n"));
                }
            }
            _ => {}
        }
    }
    for row in ["configure ", "make "] {
        assert!(
            inputs.lines().any(|line| line.starts_with(row)),
            "the command block gives no row of {row:?}: {}",
            block.join("\n")
        );
    }
    inputs
}

/// The arguments of `command` as a shell parts them: at white space outside double quotes. The
/// quotes go, and every byte between two of them stays.
fn words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut begun) = (false, false);
    for byte in command.chars() {
        if byte == '"' {
            quoted = !quoted;
            begun = true;
        } else if byte.is_whitespace() && !quoted {
            if begun {
                words.push(std::mem::take(&mut word));
            }
            begun = false;
        } else {
            word.push(byte);
            begun = true;
        }
    }
    if begun {
        words.push(word);
    }
    assert!(!quoted, "a quotation of {command:?} does not end");
    words
}

/// Writes the answers of the metadata of the install at `prefix`, one file for each query of
/// [`PKG_CONFIG`]. They name `root` as the include root and the core `native` in the flags.
fn metadata(prefix: &Path, root: &Path) {
    let root = include_word(root);
    let answers = [
        (
            "cflags",
            format!("-I{root} -include rte_config.h -march=native"),
        ),
        ("includedir", root.to_owned()),
        ("prefix", shown(prefix).to_owned()),
        ("libs", format!("-L{}/lib -lrte_eal", shown(prefix))),
    ];
    for (query, answer) in answers {
        write(
            &prefix.join("lib/pkgconfig").join(query),
            format!("{answer}\n"),
        );
    }
}

/// The `Source` line of a build record of the pinned install: the two commits of forty digits that
/// the crate's `src/lib.rs` names in the sentence that opens "The pinned install is", SPDK's first
/// and then its `dpdk` submodule's.
fn pinned_source() -> String {
    let root = fs::read_to_string(spdk_sys().join("src/lib.rs")).expect("the crate's root reads");
    let (_, rest) = root
        .split_once("The pinned install is")
        .expect("the crate's root holds the sentence on the pinned install");
    let rest = rest.replace("\n//!", "");
    // The sentence ends at its first period ahead of a space: the periods of the tag stand ahead of
    // digits.
    let sentence = rest.split(". ").next().unwrap_or(&rest);
    let commits: Vec<&str> = sentence
        .split('`')
        .filter(|word| word.len() == 40 && word.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .collect();
    let [spdk, dpdk] = commits[..] else {
        panic!("the sentence names not two commits of forty digits: {sentence}");
    };
    let submodule = sentence
        .find("`dpdk`")
        .expect("the sentence names the `dpdk` submodule");
    assert!(
        sentence.find(spdk) < Some(submodule) && Some(submodule) < sentence.rfind(dpdk),
        "the sentence names SPDK's commit ahead of its `dpdk` submodule and that one's behind it: \
         {sentence}"
    );
    format!("Source: SPDK {spdk} DPDK {dpdk}\n")
}

/// A scratch copy of the crate's tree for `record`, which writes the install record it selects: the
/// crate's `native` directory, a launcher that starts the tools binary Cargo built for this test,
/// and the stand-in `pkg-config`.
struct Tree<'a> {
    scratch: &'a Scratch,
    /// The copy's `crates/spdk-sys`.
    spdk_sys: PathBuf,
    /// The `Source` line of a build record of the pinned install, which [`pinned_source`] gives.
    source: String,
    /// The machine, which [`machine`] gives.
    machine: String,
}

impl<'a> Tree<'a> {
    fn new(scratch: &'a Scratch) -> Self {
        let top = scratch.0.join("tree");
        let spdk_sys = top.join("crates/spdk-sys");
        directory(&spdk_sys.join("src/generated/installs"));
        let launcher = format!(
            "#!/bin/bash\nexec {} {} \"$@\"\n",
            shell_word(Path::new(env!("CARGO_BIN_EXE_kestrike-tools"))),
            shell_word(&top)
        );
        for (directory_of, name, text) in [
            (top.join("scripts"), "tool.sh", launcher.as_str()),
            (scratch.0.join("bin"), "pkg-config", PKG_CONFIG),
        ] {
            directory(&directory_of);
            executable(&directory_of.join(name), text);
        }
        write(&scratch.0.join("stand_in.c"), "int stand_in;\n");
        let native = self::spdk_sys().join("native");
        // `cp` writes the copy's scripts, which the cases start, and they go through no `stand_in`:
        // `cp` starts no child and has ended where the runner returns, so no process holds one of
        // them open for writing at its start.
        for words in [
            &["cp", "-R", shown(&native), shown(&spdk_sys)][..],
            &["cc", "-c", "stand_in.c"][..],
            &["ar", "rcs", "stand_in.a", "stand_in.o"][..],
        ] {
            let mut command = program(words[0], scratch);
            command.args(&words[1..]).current_dir(&scratch.0);
            let output = bounded(command, LIMIT);
            assert!(
                output.status.success(),
                "{words:?} fails: {}",
                said(&output)
            );
        }
        Self {
            scratch,
            spdk_sys,
            source: pinned_source(),
            machine: machine(scratch),
        }
    }

    /// Runs the copy's `native/install.sh` with the stand-in `pkg-config` first on `PATH`, under
    /// `timeout`, which sends the script's shell `SIGTERM` at [`INSIDE`] and then exits with 124.
    /// A run that `timeout` ended is no answer of the script. Under `record` the script's trap has
    /// ended its job by then, the streams close, and the case fails here, by a line of its own.
    /// Under `measure`, where the script sets no trap and runs the word in a subshell, the shell
    /// ends at the signal and the subshell runs on with the streams: where it ends inside the
    /// runner's limit the case fails here as well, and where it hangs the case fails at the
    /// runner's limit, by the runner's line.
    ///
    /// `setsid` and `setpriv` stand between the two. `setsid` gives the script's shell a session
    /// and a group of its own, so the runner's hard stop, which goes to the group of `timeout`,
    /// ends no shell ahead of a trap it has set. `setpriv` gives the shell `SIGTERM` as its
    /// parent-death signal: where the runner stops `timeout`, and where the test process is ended
    /// hard and the runner's own signal ends `timeout`, the shell gets `SIGTERM`, and under
    /// `record` its trap ends the job's group as at the limit.
    ///
    /// The command is a lane's, so its processes carry the lane's marker. The lane drops at the
    /// call's end, on a return and on an unwind, and ends each process that still carries the
    /// marker, ahead of the case's next step.
    #[track_caller]
    fn install_sh(&self, args: &[&str]) -> Output {
        let lane = Lane::new();
        let mut command = lane.command("timeout");
        command
            .args(["--foreground", "-s", "TERM"])
            .arg(INSIDE.as_secs().to_string())
            .args(["setsid", "setpriv", "--pdeathsig", "TERM"])
            .arg("bash")
            .arg(self.spdk_sys.join("native/install.sh"))
            .args(args)
            .env("TMPDIR", self.scratch.0.join("tmp"))
            .env("PATH", led_by(&self.scratch.0.join("bin")));
        let call = format!("{command:?}");
        let output = bounded(command, LIMIT);
        assert_ne!(
            output.status.code(),
            Some(124),
            "{call} ran past {INSIDE:?}, and `timeout` ended it: {}",
            said(&output)
        );
        output
    }

    /// Writes a stand-in install under the scratch directory's `name`, with `lcores` in its
    /// `rte_build_config.h`, and returns the prefix. Beside its headers the install holds what
    /// `record` reads of one: its metadata, an archive of SPDK and one of DPDK, the build inputs, and
    /// the build record that the copy's `measure` prints for it.
    fn install(&self, name: &str, lcores: u32) -> PathBuf {
        let prefix = self.scratch.0.join(name);
        let root = prefix.join("include");
        directory(&prefix);
        install_headers(&root, &prefix, lcores);
        metadata(&prefix, &root);
        let archive = written(&self.scratch.0, "stand_in.a");
        for name in ["librte_eal.a", "libspdk_nvme.a"] {
            write(&prefix.join("lib").join(name), &archive);
        }
        write(
            &prefix.join("share/spdk-sys/build-inputs.txt"),
            build_inputs(),
        );
        let work = self.scratch.0.join(format!("measure-{name}"));
        directory(&work);
        let measured = self.install_sh(&[
            "measure",
            shown(&prefix.join("lib")),
            shown(&root),
            shown(&work),
        ]);
        assert!(
            measured.status.success(),
            "measure refuses the stand-in install {name}: {}",
            said(&measured)
        );
        write(
            &prefix.join("share/spdk-sys/build.txt"),
            [self.source.as_bytes(), &measured.stdout].concat(),
        );
        prefix
    }

    /// The install record that `record` selects for a stand-in install.
    fn record_file(&self) -> PathBuf {
        self.spdk_sys.join(format!(
            "src/generated/installs/{}-unknown-linux-gnu-native",
            self.machine
        ))
    }

    /// The bytes of the install record as a call of `record` left it.
    #[track_caller]
    fn record(&self) -> Vec<u8> {
        written(
            &self.spdk_sys.join("src/generated/installs"),
            &format!("{}-unknown-linux-gnu-native", self.machine),
        )
    }

    /// Writes the record as the generator writes one of an install whose include root is `root` and
    /// whose headers digest as `digest`, with no lineage, and returns its text.
    fn write_record(&self, root: &Path, digest: &str) -> String {
        let text = format!(
            "Target: {}-unknown-linux-gnu. Flags: -I{} -include rte_config.h -march=native -Inative\n\
             Header digest: {digest}\nOutput: 0000000000000000\n",
            self.machine,
            include_word(root)
        );
        write(&self.record_file(), &text);
        text
    }

    /// Starts `record` over the install at `prefix` and holds that the script takes it: it ends at 0
    /// and leaves as the record the text `asked`, whole, by its bytes. Behind the call the
    /// install's build record and each of its headers hold the bytes they held ahead of it.
    #[track_caller]
    fn record_takes(&self, prefix: &Path, asked: &str) {
        let held = build_record(prefix);
        let laid = laid_headers(prefix);
        let ran = self.install_sh(&["record", shown(prefix)]);
        headers_stand(prefix, &laid);
        assert!(
            ran.status.success(),
            "record refuses the install at {}: {}",
            prefix.display(),
            said(&ran)
        );
        same(
            &self.record(),
            asked.as_bytes(),
            &format!(
                "behind the install at {} the record is the text the case wrote down ahead",
                prefix.display()
            ),
        );
        same(
            &build_record(prefix),
            &held,
            &format!(
                "record leaves the build record of the install at {} as it stood",
                prefix.display()
            ),
        );
    }

    /// Starts `record` over the install at `prefix` and holds that the script turns it down for its
    /// headers, in its own words. It exits with 1, the status of the script's `die`. The last line
    /// it says is the script's line for this mismatch, whole, and no other line names a digest:
    /// the line opens with `install.sh:` and the record as the script names it, gives the stored
    /// digest `recorded` to the record, "records headers with digest", and the measured digest
    /// `install`, which is another, to the install, "this install's headers digest", and ends with
    /// the script's advice, which names the install. The script leaves the record as `stood`, and
    /// the install's build record and each of its headers as they stood ahead of the call.
    #[track_caller]
    fn record_refuses(&self, prefix: &Path, stood: &str, recorded: &str, install: &str) {
        assert_ne!(
            install, recorded,
            "premise: the install's headers digest otherwise than the record's"
        );
        let held = build_record(prefix);
        let laid = laid_headers(prefix);
        let ran = self.install_sh(&["record", shown(prefix)]);
        headers_stand(prefix, &laid);
        let refusal = said(&ran);
        assert_eq!(
            ran.status.code(),
            Some(1),
            "record ends with {} over the install at {}, which is not the exit with 1 of the \
             script's `die`: {refusal}",
            ran.status,
            prefix.display()
        );
        let own = format!(
            "install.sh: src/generated/installs/{}-unknown-linux-gnu-native records headers with \
             digest {recorded}, and this install's headers digest {install}; run regenerate.sh \
             against this install, then install.sh record {}",
            self.machine,
            shown(prefix)
        );
        let naming: Vec<&str> = refusal
            .lines()
            .filter(|line| line.contains(recorded) || line.contains(install))
            .collect();
        assert!(
            naming == [own.as_str()] && refusal.lines().last() == Some(own.as_str()),
            "record's last line is not its own for this mismatch, or another line names a digest\n \
             asked: {own:?}\n said: {refusal}"
        );
        same(
            &self.record(),
            stood.as_bytes(),
            "a refused install leaves the record as it was",
        );
        same(
            &build_record(prefix),
            &held,
            &format!(
                "a refused install keeps its build record as it stood, at {}",
                prefix.display()
            ),
        );
    }
}

/// The bytes of the build record of the install at `prefix`.
#[track_caller]
fn build_record(prefix: &Path) -> Vec<u8> {
    written(prefix, "share/spdk-sys/build.txt")
}

/// Each header that [`install_headers`] lays under the include root of the install at `prefix`,
/// with its bytes as they stand, read by the bounded reader.
#[track_caller]
fn laid_headers(prefix: &Path) -> Vec<(&'static str, Vec<u8>)> {
    let root = prefix.join("include");
    HEADERS
        .into_iter()
        .chain(["rte_config.h", "rte_build_config.h", "spdk/config.h"])
        .map(|name| (name, written(&root, name)))
        .collect()
}

/// Holds each header of the install at `prefix` to the bytes `laid`, which [`laid_headers`] read
/// ahead of a call of `record`: the script reads an install's headers and changes none.
#[track_caller]
fn headers_stand(prefix: &Path, laid: &[(&'static str, Vec<u8>)]) {
    for ((name, before), (_, behind)) in laid.iter().zip(laid_headers(prefix)) {
        same(
            &behind,
            before,
            &format!(
                "record leaves the header {name} of the install at {} as it stood",
                prefix.display()
            ),
        );
    }
}

/// The text that a taken install leaves as the record, for a record that stood as `stood`, with
/// no lineage, and an install whose build record is `build`: the record's lines and, behind them,
/// the lineage, which is the `Source` line and the `Patches` line of the build record and no line
/// more.
fn taken(stood: &str, build: &[u8]) -> String {
    let build = std::str::from_utf8(build).expect("the install's build record is UTF-8");
    let line = |name: &str| {
        let mut held = build
            .split_inclusive('\n')
            .filter(|line| line.starts_with(name));
        match (held.next(), held.next()) {
            (Some(line), None) => line,
            _ => panic!("the build record holds not one line of {name:?}: {build}"),
        }
    };
    format!("{stood}{}{}", line("Source: "), line("Patches: "))
}

/// `record` takes an install at another prefix than its record's, where the headers of the two
/// differ in their prefix alone. The record is the one of a first install: it names that install's
/// include root and holds the digest of headers that name that install's prefix. No directory
/// stands at that prefix; the second install stands at its own. `record` is started once, over the
/// second install. It ends at 0, and the record is, whole, the text the case wrote down ahead of
/// the start: its three lines and the second install's lineage.
#[test]
fn record_takes_an_install_at_another_prefix_than_its_record_s() {
    let scratch = case_scratch();
    let tree = Tree::new(&scratch);
    let second = tree.install("second", 128);
    let first = scratch.0.join("first");
    let named = scratch.0.join("named");
    install_headers(&named, &first, 128);
    let recorded = digest(&scratch, &named, None);

    let stood = tree.write_record(&first.join("include"), &recorded);
    tree.record_takes(&second, &taken(&stood, &build_record(&second)));
}

/// `record` refuses an install that differs from its record in one further define. The record is
/// the one of a first install, as in the case of another prefix. `record` is started once, over an
/// install at another prefix with the define changed. It exits with 1, its last line is the
/// script's whole line for the mismatch, and the record holds the bytes it held. The line names
/// the record's digest and the install's with its prefix replaced by the record's, which is the
/// raw digest of a twin: headers that name the first prefix and hold the changed define.
#[test]
fn record_refuses_an_install_with_one_further_define_changed_and_names_both_digests() {
    let scratch = case_scratch();
    let tree = Tree::new(&scratch);
    let third = tree.install("third", 256);
    let first = scratch.0.join("first");
    let (named, twin) = (scratch.0.join("named"), scratch.0.join("twin"));
    install_headers(&named, &first, 128);
    install_headers(&twin, &first, 256);
    let recorded = digest(&scratch, &named, None);
    let changed = digest(&scratch, &twin, None);

    let stood = tree.write_record(&first.join("include"), &recorded);
    tree.record_refuses(&third, &stood, &recorded, &changed);
}

/// Where an include root gives no prefix, `record` compares the digest of the raw bytes and guesses
/// no prefix; where both roots give one, the raw digest is not what it compares. An include root
/// gives no prefix for an install whose metadata names it through a link, another path than its
/// prefix and `/include`, and for a record whose include root does not end in `/include`. `record`
/// is started five times, each over a record the case lays for that start:
///
/// - the linked install against a record that holds the digest of its headers with the link's lead
///   replaced by the record's prefix, as a prefix guessed from the include root would have it:
///   turned down, with the install's raw digest named;
/// - the first install against a record whose include root ends otherwise and which holds the raw
///   digest of headers with one further define: turned down, with its raw digest named;
/// - the first install against a record whose include root ends otherwise and which holds the
///   digest of the first install's headers under the parent of that root, as a prefix guessed for
///   the record would have it: turned down, with its raw digest named;
/// - the second install, at a prefix of its own, against a record at the first install's include
///   root that holds the second install's raw digest: turned down, with the digest named that its
///   headers have with its prefix replaced by the record's;
/// - the linked install against a record that holds its raw digest, although the record names
///   another prefix: taken, and the record is, whole, its three lines and the install's lineage.
///
/// One header of the first install and of the linked one holds a quoted lead at the link, which is
/// the prefix of neither.
#[test]
fn record_compares_the_raw_digest_where_an_include_root_gives_no_prefix() {
    let scratch = case_scratch();
    let tree = Tree::new(&scratch);
    let first = tree.install("first", 128);
    let odd = tree.install("odd", 128);
    let second = tree.install("second", 128);
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&odd, &link).expect("the link to the install is made");
    let linked = link.join("include");
    metadata(&odd, &linked);
    let led = |lead: &Path| format!("#define STAND_IN_LINKED \"{}/lib\"\n", shown(lead));
    for install in [&first, &odd] {
        write(&install.join("include/rte_eal.h"), led(&link));
    }
    let elsewhere = scratch.0.join("elsewhere/headers");
    let [further, by_link, under, named] =
        ["further", "by-link", "under", "named"].map(|name| scratch.0.join(name));
    install_headers(&further, &scratch.0.join("third"), 256);
    install_headers(&by_link, &odd, 128);
    write(&by_link.join("rte_eal.h"), led(&first));
    install_headers(&under, &scratch.0.join("elsewhere"), 128);
    write(&under.join("rte_eal.h"), led(&link));
    install_headers(&named, &first, 128);
    let plain = digest(&scratch, &first.join("include"), None);
    let raw = digest(&scratch, &linked, None);
    let [further, by_link, under, named] =
        [further, by_link, under, named].map(|root| digest(&scratch, &root, None));
    let other = digest(&scratch, &second.join("include"), None);

    let stood = tree.write_record(&first.join("include"), &by_link);
    tree.record_refuses(&odd, &stood, &by_link, &raw);

    let stood = tree.write_record(&elsewhere, &further);
    tree.record_refuses(&first, &stood, &further, &plain);
    let stood = tree.write_record(&elsewhere, &under);
    tree.record_refuses(&first, &stood, &under, &plain);

    let stood = tree.write_record(&first.join("include"), &other);
    tree.record_refuses(&second, &stood, &other, &named);

    let stood = tree.write_record(&first.join("include"), &raw);
    tree.record_takes(&odd, &taken(&stood, &build_record(&odd)));
}

/// The next install meets the record that the last one left. `record` takes the first install,
/// and the case writes the record no more. `record` then takes the second install, which differs
/// from the first in its prefix alone, against the record as the first start left it, with its
/// lineage: it ends at 0 and the record holds, whole, the bytes it held. A third install, with one
/// further define, then meets that record and is turned down in the script's own line, and the
/// record holds the bytes it held.
#[test]
fn record_takes_the_next_install_against_the_record_the_last_one_left() {
    let scratch = case_scratch();
    let tree = Tree::new(&scratch);
    let first = tree.install("first", 128);
    let second = tree.install("second", 128);
    let third = tree.install("third", 256);
    let twin = scratch.0.join("twin");
    install_headers(&twin, &first, 256);
    let recorded = digest(&scratch, &first.join("include"), None);
    let changed = digest(&scratch, &twin, None);

    let stood = tree.write_record(&first.join("include"), &recorded);
    let left = taken(&stood, &build_record(&first));
    tree.record_takes(&first, &left);
    tree.record_takes(&second, &left);
    tree.record_refuses(&third, &left, &recorded, &changed);
}
