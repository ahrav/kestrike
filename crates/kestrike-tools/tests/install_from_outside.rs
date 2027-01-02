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
//! The cases start every other program, `bash`, `cp`, `cc`, `ar`, `uname` and `timeout`, through
//! the tests' shared runner, `restart::bounded`, which ends a program's process group at
//! `rust_lane::LIMIT` and bounds the bytes it keeps of the two streams. Each starts with `TMPDIR` on
//! a directory of the case that only its owner can use, and with the Bash controls of the caller's
//! environment taken out. `install.sh` runs under `timeout`, `setsid` and `setpriv`: its shell has
//! a session of its own and gets `SIGTERM` ahead of the runner's limit, where the runner stops
//! `timeout` and where the test process goes, so that the script's own trap ends its job. One
//! value owns what a start of `install.sh` leaves, on every way out of the start, and ends it
//! ahead of the end of the case's scratch directory. A case lays each file under a held parent and
//! reads what a script may have written by the bounded reader, so a link or a FIFO that a script
//! left fails the case and is neither followed nor opened. The digest script takes a `cc` that is
//! GCC.
#![cfg(target_os = "linux")]

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Signal, pidfd_send_signal};

use crate::paths::tests::{Scratch, private_dir};
use crate::process_support::opened;
use crate::restart::{bounded, shell_word};
use crate::rust_lane::tree::{EVIDENCE_LIMIT, Tree as Held};
use crate::rust_lane::{LIMIT, led_by, marker};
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
/// sends the script `SIGTERM`, and the script's trap then ends the process group of its job, which
/// the runner's `SIGKILL` of the first group does not reach. The trap waits some five seconds for
/// the job's end ahead of its own `SIGKILL`, so the ten seconds hold it.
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

/// Makes the directory `path` and the directories above it, each with mode 0700 and with no link
/// followed beneath the cases' scratch root.
fn directory(path: &Path) {
    let (held, beneath) = beneath(&path.join("entry"));
    if let Err(error) = held.parent(&beneath, true) {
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

/// A start of the program `name` for a case. Its `TMPDIR` is the directory `tmp` of the case's
/// scratch, so what a script makes with `mktemp` stands under the case and goes with it, whatever
/// the test process's own `TMPDIR` names. The Bash controls that the test process's environment
/// may hold are taken out, so a `bash` of the case sources no file and takes no option from it.
fn program(name: &str, scratch: &Scratch) -> Command {
    let mut command = Command::new(name);
    command.env("TMPDIR", scratch.0.join("tmp"));
    for control in [
        "BASH_ENV",
        "CDPATH",
        "SHELLOPTS",
        "BASHOPTS",
        "BASH_XTRACEFD",
        "POSIXLY_CORRECT",
    ] {
        command.env_remove(control);
    }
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
fn digest(scratch: &Scratch, root: &Path, prefixes: Option<(&Path, &Path)>) -> String {
    let mut command = program("bash", scratch);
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
/// A command is read as a shell reads it, but for the comment's layout: a line that ends in a
/// backslash goes on in the next line, whose marker and indentation belong to the comment and not
/// to the command. White space parts two arguments outside double quotes, and between two quotes
/// every byte is the argument's, so a make variable's value keeps its own spaces.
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
        let text = line
            .strip_prefix("//!")
            .expect("a line of the block opens with the comment's marker")
            .trim_start();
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

/// The variable by which a start of `install.sh` marks its processes. Its value is a word of that
/// start alone, and a process keeps it in the environment it was started with.
const START: &str = "KESTRIKE_OUTSIDE_START";

/// The time a process of a start has to end by itself where the runner has returned or unwound,
/// with no signal sent: a member that is just ending still holds the word for a moment.
const GRACE: Duration = Duration::from_secs(3);

/// The time the processes of a start have to end behind `SIGTERM`, and then behind `SIGKILL`. The
/// script's trap waits some five seconds for its job ahead of its own `SIGKILL`.
const ENDING: Duration = Duration::from_secs(10);

/// Whether the file `kind` of the process `id` under `/proc` holds `word`: the one place that
/// reads the process table. A process whose file this user cannot read holds none for the cases,
/// and neither does one that has ended and waits for its parent.
fn holds(id: libc::pid_t, kind: &str, word: &str) -> bool {
    fs::read(format!("/proc/{id}/{kind}")).is_ok_and(|bytes| {
        bytes
            .windows(word.len())
            .any(|held| held == word.as_bytes())
    })
}

/// The processes whose file `kind` holds `word`, each as its id and command line.
fn holding(kind: &str, word: &str) -> Vec<String> {
    let ids = fs::read_dir("/proc").expect("the process table lists");
    ids.flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<libc::pid_t>().ok())
        .filter(|id| holds(*id, kind, word))
        .map(|id| {
            let line = fs::read(format!("/proc/{id}/cmdline")).unwrap_or_default();
            format!("{id} {}", String::from_utf8_lossy(&line).replace('\0', " "))
        })
        .collect()
}

/// One start of `install.sh`, and the one owner of its clean-up. The start's processes are those
/// of this user that hold its word in their environment: `timeout`, the script's shell behind
/// `setsid`, which the runner's hard stop of its own group does not reach, and the job that the
/// script starts in a group of its own. A process started with an emptied environment holds no
/// word and is not found.
///
/// The owner runs where the value drops, on every way out of [`Tree::install_sh`], return and
/// unwind, and so ahead of the end of the case's scratch directory. It gives what it finds
/// [`GRACE`] to end by itself. What stands then was left behind: it gets `SIGTERM`, and what
/// stands [`ENDING`] later gets `SIGKILL`. A signal goes through a process descriptor and only
/// where the process it names holds the word behind the descriptor's open, so none goes to a
/// process that took the id of an ended one.
///
/// A process left behind fails the start where the runner returned an output: the script had
/// ended, and what it left could change the files the case reads next. Where the thread unwinds
/// already, the owner prints what it did.
struct Start {
    word: String,
    call: String,
}

impl Start {
    /// Marks `command`, which starts `install.sh`, with a word of its own.
    fn of(command: &mut Command) -> Self {
        let word = marker();
        command.env(START, &word);
        let call = format!("{command:?}");
        Self { word, call }
    }

    /// Ends what the start left behind and returns what it did to which process, or `None` where
    /// every process of the start ended by itself.
    fn ended(&self) -> Option<String> {
        let begun = Instant::now();
        let (mut left, mut stopped) = (Vec::new(), Vec::new());
        let standing = loop {
            let found = holding("environ", &self.word);
            let waited = begun.elapsed();
            if found.is_empty() || waited > GRACE + ENDING * 2 {
                break found;
            }
            let (list, signal) = if waited > GRACE + ENDING {
                (&mut stopped, Signal::KILL)
            } else {
                (&mut left, Signal::TERM)
            };
            let begun_to_signal = waited > GRACE;
            for process in found.into_iter().filter(|_| begun_to_signal) {
                let id = process.split(' ').next().and_then(|id| id.parse().ok());
                if !list.contains(&process)
                    && let Some(id) = id
                    && let Ok(held) = opened(id)
                    && holds(id, "environ", &self.word)
                {
                    let _ = pidfd_send_signal(&held, signal);
                    list.push(process);
                }
            }
            thread::sleep(Duration::from_millis(20));
        };
        (!left.is_empty() || !stopped.is_empty()).then(|| {
            format!(
                "left behind {GRACE:?} later, they got SIGTERM: {left:?}; {ENDING:?} later, these \
                 got SIGKILL: {stopped:?}; these stand yet: {standing:?}"
            )
        })
    }
}

impl Drop for Start {
    fn drop(&mut self) {
        let did = self.ended();
        if thread::panicking() {
            let did = did.unwrap_or_else(|| "each of its processes ended by itself".to_owned());
            eprintln!(
                "{} did not return an output that a case takes; {did}. Where the runner says \
                 that the binary does not start, `timeout` is the program that is missing.",
                self.call
            );
        } else if let Some(did) = did {
            panic!("{} ended, and processes of it were {did}", self.call);
        }
    }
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
    /// `timeout`, which sends the script `SIGTERM` at [`INSIDE`] and then exits with 124. A run that
    /// `timeout` ended is no answer of the script: it fails the case here, by a line of its own.
    ///
    /// `setsid` and `setpriv` stand between the two. `setsid` gives the script's shell a session
    /// and a group of its own, so the runner's hard stop, which goes to the group of `timeout`,
    /// ends no shell ahead of its trap. `setpriv` gives the shell `SIGTERM` as its parent-death
    /// signal: where the runner stops `timeout`, and where the test process is ended hard and the
    /// runner's own signal ends `timeout`, the shell gets `SIGTERM` and its trap ends the job's
    /// group as at the limit. A [`Start`] owns what is left on every way out of the call.
    #[track_caller]
    fn install_sh(&self, args: &[&str]) -> Output {
        let mut command = program("timeout", self.scratch);
        command
            .args(["--foreground", "-s", "TERM"])
            .arg(INSIDE.as_secs().to_string())
            .args(["setsid", "setpriv", "--pdeathsig", "TERM"])
            .arg("bash")
            .arg(self.spdk_sys.join("native/install.sh"))
            .args(args)
            .env("PATH", led_by(&self.scratch.0.join("bin")));
        let start = Start::of(&mut command);
        let output = bounded(command, LIMIT);
        assert_ne!(
            output.status.code(),
            Some(124),
            "{} ran past {INSIDE:?}, and `timeout` ended it: {}",
            start.call,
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
    /// and leaves the record as `stood`, the three lines the case wrote, with the install's `Source`
    /// line and its `Patches` line behind them, each once in the record. The two lines are the ones
    /// the install's build record held ahead of the call, and behind the call that file and each
    /// header of the install hold the bytes they held. Returns the record's text as the call left
    /// it; that no line stands behind the two is the hold of a case of its own.
    #[track_caller]
    fn record_takes(&self, prefix: &Path, stood: &str) -> String {
        let held = build_record(prefix);
        let laid = laid_headers(prefix);
        let lines = std::str::from_utf8(&held).expect("the install's build record is UTF-8");
        let expected = format!("{stood}{}", lineage(lines));
        let ran = self.install_sh(&["record", shown(prefix)]);
        headers_stand(prefix, &laid);
        assert!(
            ran.status.success(),
            "record refuses the install at {}: {}",
            prefix.display(),
            said(&ran)
        );
        let left = self.record();
        assert!(
            left.starts_with(expected.as_bytes()),
            "record leaves the record's three lines and, behind them, the lineage that the install \
             at {} held ahead of the call\n found: {:?}\n asked to open with: {expected:?}",
            prefix.display(),
            String::from_utf8_lossy(&left)
        );
        let left = String::from_utf8(left).expect("the record is UTF-8");
        for name in ["Source: ", "Patches: "] {
            assert_eq!(
                left.lines().filter(|line| line.starts_with(name)).count(),
                1,
                "record leaves one line of {name:?} in the record: {left}"
            );
        }
        same(
            &build_record(prefix),
            &held,
            &format!(
                "record leaves the build record of the install at {} as it stood",
                prefix.display()
            ),
        );
        left
    }

    /// Starts `record` over the install at `prefix` and holds that the script turns it down for its
    /// headers, in its own words. It exits with 1, the status of the script's `die`. The last line
    /// it says is the script's line for this mismatch, and no other line names a digest: the line
    /// opens with `install.sh:` and the record as the script names it, gives the stored digest
    /// `recorded` to the record, "records headers with digest", and the measured digest `install`,
    /// which is another, to the install, "this install's headers digest", and each digest ends
    /// where its 64 digits end. The advice that the script gives behind the second digest is not
    /// compared. The script leaves the record as `stood`, and the install's build record and each
    /// of its headers as they stood ahead of the call.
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
             digest {recorded}, and this install's headers digest {install}; ",
            self.machine
        );
        let naming: Vec<&str> = refusal
            .lines()
            .filter(|line| line.contains(recorded) || line.contains(install))
            .collect();
        assert!(
            matches!(naming[..], [line] if line.starts_with(&own) && refusal.lines().last() == Some(line)),
            "record's last line is not its own for this mismatch, or another line names a digest\n \
             asked to open with: {own:?}\n said: {refusal}"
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

/// The lineage that a build record of the text `build` gives, which is two lines: its `Source` line
/// and its `Patches` line, as the record holds them.
fn lineage(build: &str) -> String {
    let line = |name: &str| {
        let mut held = build
            .split_inclusive('\n')
            .filter(|line| line.starts_with(name));
        match (held.next(), held.next()) {
            (Some(line), None) => line,
            _ => panic!("the build record holds not one line of {name:?}: {build}"),
        }
    };
    format!("{}{}", line("Source: "), line("Patches: "))
}

/// A record's lineage is the two lines that pin the build's inputs, and no line more. Behind a taken
/// install the record holds its three lines and, behind them, the `Source` line and the `Patches`
/// line of the install's build record, as that record held them ahead of the call; no other line
/// of the build record comes into the install record. The case holds it at each layout that the
/// cases take an install at: the install the record was taken at, one at another prefix, one whose
/// include root is named through a link, a record whose include root does not end in `/include`,
/// and the install at another prefix once more with the first install's directory moved aside.
#[test]
fn record_lays_the_two_lines_of_the_lineage_behind_the_record_and_no_line_more() {
    let scratch = case_scratch();
    let tree = Tree::new(&scratch);
    let first = tree.install("first", 128);
    let second = tree.install("second", 128);
    let odd = tree.install("odd", 128);
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&odd, &link).expect("the link to the install is made");
    let linked = link.join("include");
    metadata(&odd, &linked);
    let root = first.join("include");
    let elsewhere = scratch.0.join("elsewhere/headers");
    let plain = digest(&scratch, &root, None);
    let raw = digest(&scratch, &linked, None);

    for (install, stored, recorded, aside) in [
        (&first, &root, &plain, false),
        (&second, &root, &plain, false),
        (&odd, &root, &raw, false),
        (&first, &elsewhere, &plain, false),
        (&second, &root, &plain, true),
    ] {
        if aside {
            fs::rename(&first, scratch.0.join("aside")).expect("the first install moves aside");
        }
        let stood = tree.write_record(stored, recorded);
        let held = build_record(install);
        let lines = std::str::from_utf8(&held).expect("the install's build record is UTF-8");
        let left = tree.record_takes(install, &stood);
        assert_eq!(
            left,
            format!("{stood}{}", lineage(lines)),
            "behind the install at {} the record at {} holds its three lines, the two lines of \
             the lineage and no line more",
            install.display(),
            stored.display()
        );
    }
}

/// `record` takes the install its record was taken at, and it takes an install at another prefix
/// where the headers of the two differ in their prefix alone. Behind each call the record holds its
/// three lines as they stood and, behind them, the install's lineage. Where the
/// digest is taken of the raw bytes, `record` refuses the second install and names both digests.
///
/// The digest `record` takes is the one with the prefix replaced, and the digest of the raw bytes is
/// none it takes beside it. Against a record at the first install's include root that holds the
/// digest of the second install's raw bytes, which is another than the first install's, `record`
/// turns the second install down: it gives that digest to the record and the one it computed, which
/// is the first install's, to the install, and leaves the record as it stood. It turns the first
/// install down against that record in the same words. Both digests are taken ahead of every
/// `record`.
///
/// The record's prefix is the one its include root spells, whether a directory stands there or not:
/// with the first install's directory moved aside and its spelling kept in the record, the second
/// install is taken and turned down as before.
#[test]
fn record_takes_an_install_at_another_prefix_than_its_record_s() {
    let scratch = case_scratch();
    let tree = Tree::new(&scratch);
    let first = tree.install("first", 128);
    let second = tree.install("second", 128);
    let root = first.join("include");
    let recorded = digest(&scratch, &root, None);
    let raw = digest(&scratch, &second.join("include"), None);

    let stood = tree.write_record(&root, &recorded);
    tree.record_takes(&first, &stood);
    let stood = tree.write_record(&root, &raw);
    tree.record_refuses(&first, &stood, &raw, &recorded);

    let stood = tree.write_record(&root, &recorded);
    tree.record_takes(&second, &stood);
    let stood = tree.write_record(&root, &raw);
    tree.record_refuses(&second, &stood, &raw, &recorded);

    fs::rename(&first, scratch.0.join("aside")).expect("the first install moves aside");
    let stood = tree.write_record(&root, &recorded);
    tree.record_takes(&second, &stood);
    let stood = tree.write_record(&root, &raw);
    tree.record_refuses(&second, &stood, &raw, &recorded);
}

/// `record` refuses an install that differs from its record in one further define: it exits with
/// 1, leaves the record as it stood and names both digests on its last line, the record's and the
/// install's with its prefix replaced by the record's. The second is the raw digest of a twin, which
/// holds each header that the install holds with the record's prefix on the line that names it, and
/// it is another than the record's.
///
/// A record that holds a lineage is turned down the same way. The record as a taken call left it,
/// its three lines and the lineage, meets its own install with one header changed behind that call:
/// `record` gives the two digests their roles and leaves the record with its lineage.
#[test]
fn record_refuses_an_install_with_one_further_define_changed_and_names_both_digests() {
    let scratch = case_scratch();
    let tree = Tree::new(&scratch);
    let first = tree.install("first", 128);
    let third = tree.install("third", 256);
    let recorded = digest(&scratch, &first.join("include"), None);
    let stood = tree.write_record(&first.join("include"), &recorded);
    let twin = scratch.0.join("twin");
    install_headers(&twin, &first, 256);
    let changed = digest(&scratch, &twin, None);

    tree.record_refuses(&third, &stood, &recorded, &changed);

    let taken = tree.record_takes(&first, &stood);
    write(
        &first.join("include/rte_eal.h"),
        "#define STAND_IN_LATER 1\n",
    );
    let later = digest(&scratch, &first.join("include"), None);
    tree.record_refuses(&first, &taken, &recorded, &later);
}

/// Where an include root gives no prefix, `record` compares the digest of the raw bytes and guesses
/// no prefix. That holds for an install whose metadata names its include root through a link,
/// another path than its prefix and `/include`, and for a record whose include root does not end in
/// `/include`. At each of the two layouts `record` takes the install where the record holds the
/// digest of its raw bytes, although the record names another prefix, and leaves the install's
/// lineage behind the record's three lines. It turns the install down where the record holds the
/// digest of other headers, gives each digest its role and leaves the record as it stood.
///
/// The other headers are the ones a guessed prefix gives. One header of both installs holds a
/// quoted lead at the link, which is the prefix of neither. For the linked install the other
/// headers are its own with its prefix replaced by the record's, which are the first install's,
/// and its own with the link's lead replaced by the record's prefix, as a prefix guessed from the
/// include root would have it. For the record whose include root ends otherwise, they are the
/// first install's under the parent of that root, as a prefix guessed for the record would have
/// them.
#[test]
fn record_compares_the_raw_digest_where_an_include_root_gives_no_prefix() {
    let scratch = case_scratch();
    let tree = Tree::new(&scratch);
    let first = tree.install("first", 128);
    let odd = tree.install("odd", 128);
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&odd, &link).expect("the link to the install is made");
    let linked = link.join("include");
    metadata(&odd, &linked);
    let led = |lead: &Path| format!("#define STAND_IN_LINKED \"{}/lib\"\n", shown(lead));
    for install in [&first, &odd] {
        write(&install.join("include/rte_eal.h"), led(&link));
    }
    let elsewhere = scratch.0.join("elsewhere/headers");
    let (by_link, under) = (scratch.0.join("by-link"), scratch.0.join("under"));
    install_headers(&by_link, &odd, 128);
    write(&by_link.join("rte_eal.h"), led(&first));
    install_headers(&under, &scratch.0.join("elsewhere"), 128);
    write(&under.join("rte_eal.h"), led(&link));
    let plain = digest(&scratch, &first.join("include"), None);
    let raw = digest(&scratch, &linked, None);
    let by_link = digest(&scratch, &by_link, None);
    let under = digest(&scratch, &under, None);

    let stood = tree.write_record(&first.join("include"), &raw);
    tree.record_takes(&odd, &stood);
    for other in [&plain, &by_link] {
        let stood = tree.write_record(&first.join("include"), other);
        tree.record_refuses(&odd, &stood, other, &raw);
    }

    let stood = tree.write_record(&elsewhere, &plain);
    tree.record_takes(&first, &stood);
    let stood = tree.write_record(&elsewhere, &under);
    tree.record_refuses(&first, &stood, &under, &plain);
}

/// The cases that start `record` for the ticket's sentences, under a file mode creation mask that
/// lets the group write. What a case makes is private whatever the mask is, and the tool behind
/// `record` refuses a scratch directory that its group can write, so under such a mask the cases
/// pass as under any other: the test executable starts again under the mask 002 with the case of
/// another prefix, the case of the refusal and the case of the raw comparison alone, and each of
/// them passes there.
#[test]
fn the_cases_of_record_pass_under_a_mask_that_lets_the_group_write() {
    let cases = [
        "record_takes_an_install_at_another_prefix_than_its_record_s",
        "record_refuses_an_install_with_one_further_define_changed_and_names_both_digests",
        "record_compares_the_raw_digest_where_an_include_root_gives_no_prefix",
    ]
    .map(|case| format!("install_from_outside::{case}"));
    let scratch = case_scratch();
    let mut command = program("bash", &scratch);
    command
        .args(["-c", "umask 002 && exec \"$@\"", "bash"])
        .arg(std::env::current_exe().expect("the test executable names itself"))
        .arg("--exact")
        .args(&cases);
    let output = bounded(command, LIMIT);
    let printed = String::from_utf8_lossy(&output.stdout);
    for case in &cases {
        assert!(
            output.status.success() && printed.contains(&format!("test {case} ... ok\n")),
            "under the mask 002 {case} does not pass: {printed}{}",
            said(&output)
        );
    }
}

/// The owner of a start's clean-up, where the runner ends the start early. A stand-in `install.sh`
/// starts a job in a group of its own, as the script does. A member of the job waits and holds no
/// stream of the start, and the job writes without an end, so the runner stops the start where the
/// bytes it keeps pass its bound. Its hard stop goes to its own group alone, and the stand-in has
/// no trap. Where `install_sh` has unwound, no process holds the member's word: the owner ended
/// the member ahead of the end of the case's scratch directory.
#[test]
fn a_start_that_the_runner_ends_early_leaves_no_process_of_its_job() {
    let scratch = case_scratch();
    let tree = Tree::new(&scratch);
    let word = marker();
    write(
        &tree.spdk_sys.join("native/install.sh"),
        format!(
            "set -m\n{{ sh -c 'sleep 120; : {word}' > /dev/null 2>&1 & exec cat /dev/zero; }} &\n\
             wait \"$!\"\n"
        ),
    );
    let unwound = catch_unwind(AssertUnwindSafe(|| tree.install_sh(&["record"])))
        .expect_err("the runner ends a start that writes without an end");
    let line = unwound.downcast_ref::<String>().map_or("", String::as_str);
    assert!(
        line.contains("wrote more than"),
        "the runner ends the start for the bytes it wrote: {line}"
    );
    let left = holding("cmdline", &word);
    assert!(
        left.is_empty(),
        "a member of the job stands where the start has unwound: {left:?}"
    );
}
