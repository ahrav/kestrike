use std::ffi::{OsStr, OsString};

use super::{USAGE, answer};
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::replay;

/// Each recorded row holds what an inline program of the lane script printed under Python
/// 3.9.25 for an inventory, a registry or a build's messages, and the tool's word for the same
/// read gives the same bytes and the same exit code.
#[test]
fn each_recorded_read_gives_the_program_s_output_and_exit_code() {
    replay(include_str!("recorded.json"), |row| {
        let inventory = row.dir.join("scripts/test-inventory.json");
        answer(&row.words(), inventory.as_os_str())
    });
}

/// The lane script invokes the tool with `bash scripts/tool.sh lane-read`,
/// a word and the word's operands. A word outside the tool's table, or a start with another
/// count of operands, would end its lane line with the usage.
#[test]
fn each_word_the_lane_script_starts_is_one_the_tool_serves() {
    let script = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/rust-lane.sh"),
    )
    .expect("the lane script reads");
    let start =
        regex::Regex::new(r"bash scripts/tool\.sh lane-read ([^|)\n\\]*)").expect("the pattern");
    let mut words = Vec::new();
    for found in start.captures_iter(&script) {
        let operands: Vec<OsString> = found[1].split_whitespace().map(OsString::from).collect();
        let ended = answer(&operands, OsStr::new("absent.json"));
        assert_ne!(ended, Err(Stop::exit(2, USAGE)), "{:?}", &found[0]);
        words.push(
            found[1]
                .split_whitespace()
                .next()
                .expect("a word")
                .to_owned(),
        );
    }
    words.sort();
    let served = [
        "artifact-rows",
        "build-record",
        "check-record",
        "evidence",
        "evidence",
        "exact-names",
        "fuzz-seconds",
        "isa",
        "killed",
        "killed",
        "loom-crate",
        "loom-modules",
        "measured-rows",
        "miri-controls",
        "other-features",
        "provisioned-apart",
        "qualified",
        "quint-apalache",
        "quint-archives",
        "quint-prefix",
        "test-executable",
        "tlc-digests",
        "tlc-prefix",
        "tlc-urls",
        "unheld",
        "unheld-kept",
        "verus",
        "worker-executables",
    ];
    assert_eq!(words, served);
}

#[test]
fn a_word_the_tool_does_not_serve_or_one_with_other_operands_is_refused_with_the_usage() {
    for words in [
        &[][..],
        &["loom"],
        &["loom-modules", "sync"],
        &["qualified", "isa-aarch64"],
        &["isa"],
        &["tlc-prefix"],
        &["build-record", "a", "b"],
        &["worker-executables"],
        &["other-features", "whole"],
        &["other-features", "whole", "part", "more"],
        &["unheld"],
        &["unheld", "unheld.txt", "more"],
        &["unheld-kept"],
        &["unheld-kept", "unheld.txt"],
        &["unheld-kept", "unheld.txt", "digest", "more"],
        &["killed"],
        &["killed", "kani-1"],
        &["killed", "kani-1", "kani-1.end", "more"],
        &["evidence"],
        &["evidence", "lane"],
        &["evidence", "run", "/held"],
        &["evidence", "join", "/held"],
        &["artifact-rows"],
        &["artifact-rows", "artifact.json"],
        &["artifact-rows", "artifact.json", "rows.txt"],
        &[
            "artifact-rows",
            "artifact.json",
            "rows.txt",
            "digest",
            "more",
        ],
        &["provisioned-apart"],
        &["provisioned-apart", "evidence"],
        &[
            "provisioned-apart",
            "evidence",
            "inputs.env",
            "artifact.json",
            "bzImage",
            "initrd.img",
        ],
        &[
            "provisioned-apart",
            "evidence",
            "inputs.env",
            "artifact.json",
            "bzImage",
            "initrd.img",
            "qemu",
            "more",
        ],
        &["measured-rows"],
        &["measured-rows", "rows.txt"],
        &["measured-rows", "rows.txt", "digest", "more"],
        &["exact-names"],
        &["exact-names", ".", "more"],
    ] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        let refused = answer(&args, OsStr::new("absent.json"));
        assert_eq!(refused, Err(Stop::exit(2, USAGE)), "{words:?}");
    }
}

/// The command word is the first argument as it stands: a first argument that is no UTF-8 is
/// no word the tool serves, whatever word stands behind it.
#[test]
fn a_first_argument_that_is_no_utf_8_is_refused_with_the_usage() {
    use std::os::unix::ffi::OsStringExt;

    let odd = OsString::from_vec(vec![0xff]);
    for behind in [
        &["loom-modules"][..],
        &["test-executable"],
        &["isa", "tsan"],
    ] {
        let mut args = vec![odd.clone()];
        args.extend(behind.iter().map(OsString::from));
        let refused = answer(&args, OsStr::new("absent.json"));
        assert_eq!(refused, Err(Stop::exit(2, USAGE)), "{behind:?}");
    }
}

/// On an AArch64 host the lane installs the Node.js archive of the registry's member `node.aarch64`, and a
/// registry without that member is refused ahead of the first fetch, with the archive's name.
#[test]
fn a_host_installs_the_node_archive_of_its_own_architecture_and_refuses_another_s() {
    use super::declared::{quint_archives_of, quint_prefix_of};

    let scratch = crate::paths::tests::Scratch::new("lane-read-machine");
    let registry = scratch.0.join("expected.json");
    let node = |name: &str, digit: &str| {
        let digest = digit.repeat(64);
        format!(r#""url": "https://host/node-v1-linux-{name}.tar.xz", "sha256": "{digest}""#)
    };
    let written = |node: &str| {
        let tool = |digit: &str| {
            format!(
                r#"{{"url": "https://host/{digit}", "sha256": "{0}", "install": "{0}"}}"#,
                digit.repeat(64)
            )
        };
        let (java, apalache, quint) = (tool("a"), tool("c"), tool("d"));
        let text = format!(
            r#"{{"java": {java}, "node": {{{node}}}, "apalache": {apalache}, "quint": {quint}}}"#
        );
        std::fs::write(&registry, text).expect("the registry stands");
    };
    let archive = |machine: &str| {
        let lines = quint_archives_of(registry.as_os_str(), machine)?;
        let line = lines.lines().nth(1).expect("the second archive is Node.js");
        Ok::<_, Stop>(line.to_owned())
    };
    let prefix = |machine: &str| quint_prefix_of(registry.as_os_str(), machine);
    let (own, other) = (node("x64", "1"), node("arm64", "2"));

    written(&format!(r#"{own}, "aarch64": {{{other}}}"#));
    for (machine, name, digit) in [("x86_64", "x64", "1"), ("aarch64", "arm64", "2")] {
        let digest = digit.repeat(64);
        let line = format!("node.tar.xz {digest} https://host/node-v1-linux-{name}.tar.xz");
        assert_eq!(archive(machine), Ok(line), "{machine}");
        let entry = ["a", digit, "c", "d", "d"].map(|part| part.repeat(12));
        assert_eq!(prefix(machine), Ok(format!("{}\n", entry.join("-"))));
    }

    written(&own);
    assert!(archive("x86_64").is_ok());
    let refused = Stop::refused(String::from(
        "the Node.js archive https://host/node-v1-linux-x64.tar.xz runs on x86_64, and this host is aarch64",
    ));
    assert_eq!(archive("aarch64"), Err(refused));
    written(&format!(r#"{own}, "aarch64": {{{own}}}"#));
    assert!(
        archive("aarch64").is_err(),
        "a member that names x86-64's archive"
    );
}

/// The registry declares an archive for each architecture that runs a lane with the pinned Quint.
#[test]
fn the_declaration_holds_a_node_archive_for_each_architecture() {
    use super::declared::quint_archives_of;

    let registry = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../verification/quint/expected.json");
    for machine in ["x86_64", "aarch64"] {
        quint_archives_of(registry.as_os_str(), machine).expect(machine);
    }
}
