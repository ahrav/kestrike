use std::ffi::{OsStr, OsString};

use super::declared::{quint_archives_of, quint_prefix_of, quint_registry};
use super::{USAGE, answer};
use crate::tools::json_field::document::{Stop, load};
use crate::tools::json_field::replay_support::replay;

/// Each recorded row holds what an inline program of the lane script printed under Python
/// 3.9.25 for an inventory, a registry or a build's messages, and the tool's word for the same
/// read gives the same bytes and the same exit code. The registries of the two words on the Quint
/// archives hold no host's pin, so those rows are read behind [`quint_registry`]'s look.
#[test]
fn each_recorded_read_gives_the_program_s_output_and_exit_code() {
    replay(include_str!("recorded.json"), |row| {
        let inventory = row.dir.join("scripts/test-inventory.json");
        let words = row.words();
        match words[0].to_str() {
            Some("quint-archives") => quint_archives_of(&load(&words[1])?),
            Some("quint-prefix") => quint_prefix_of(&load(&words[1])?),
            _ => answer(&words, inventory.as_os_str()),
        }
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

/// Both words read the pin of the host's architecture, and each refuses a registry that holds no whole pin for
/// it: the name of the cache entry with the archives' lines, so no cached tree of another architecture is taken.
#[test]
fn a_host_reads_one_whole_node_pin_of_its_own_architecture_ahead_of_the_cache_and_the_fetch() {
    let scratch = crate::paths::tests::Scratch::new("lane-read-machine");
    let registry = scratch.0.join("expected.json");
    let pin = |name: &str, digit: &str| {
        let digest = digit.repeat(64);
        format!(
            r#""url": "https://host/linux-x64./node-v1-linux-{name}.tar.xz", "sha256": "{digest}", "install": "{digest}""#
        )
    };
    let read = |node: &str, machine: &str| {
        let [java, apalache, quint] = ["a", "c", "d"].map(|digit| pin(digit, digit));
        let text = format!(
            r#"{{"java": {{{java}}}, "node": {{{node}}}, "apalache": {{{apalache}}}, "quint": {{{quint}}}}}"#
        );
        std::fs::write(&registry, text).expect("the registry stands");
        let registry = quint_registry(registry.as_os_str(), machine)?;
        Ok::<_, Stop>((quint_archives_of(&registry)?, quint_prefix_of(&registry)?))
    };
    let (x64, arm64) = (pin("x64", "1"), pin("arm64", "2"));

    let both = format!(r#"{x64}, "aarch64": {{{arm64}}}"#);
    for (machine, name, digit) in [("x86_64", "x64", "1"), ("aarch64", "arm64", "2")] {
        let (archives, prefix) = read(&both, machine).expect(machine);
        let digest = digit.repeat(64);
        let line =
            format!("node.tar.xz {digest} https://host/linux-x64./node-v1-linux-{name}.tar.xz");
        assert_eq!(archives.lines().nth(1), Some(line.as_str()), "{machine}");
        let entry = ["a", digit, "c", "d", "d"].map(|part| part.repeat(12));
        assert_eq!(prefix, format!("{}\n", entry.join("-")), "{machine}");
    }
    assert!(read(&x64, "x86_64").is_ok(), "no second pin");

    let url = |pin: &str| pin.split_once(", ").expect("a URL leads").0.to_owned();
    let s390x = pin("s390x", "3");
    for (row, node, machine) in [
        ("x86-64's pin alone", x64.clone(), "aarch64"),
        (
            "x86-64's pin again",
            format!(r#"{x64}, "aarch64": {{{x64}}}"#),
            "aarch64",
        ),
        (
            "a URL with no digest",
            format!(r#"{x64}, "aarch64": {{{}}}"#, url(&arm64)),
            "aarch64",
        ),
        (
            "no digest of the tree",
            format!(
                r#"{x64}, "aarch64": {{{}}}"#,
                arm64.rsplit_once(", ").expect("the tree's digest ends").0
            ),
            "aarch64",
        ),
        (
            "a third architecture's archive",
            format!(r#"{x64}, "aarch64": {{{s390x}}}"#),
            "aarch64",
        ),
        ("a third architecture's archive", s390x.clone(), "x86_64"),
        ("AArch64's archive", arm64.clone(), "x86_64"),
        (
            "a host of a third architecture",
            format!(r#"{x64}, "s390x": {{{s390x}}}"#),
            "s390x",
        ),
    ] {
        let refused = read(&node, machine).expect_err(row);
        let told = format!("{refused:?}");
        let named = format!("whose architecture is {machine}: under node");
        assert!(told.contains(&named), "{row}: {told}");
    }
}

/// The registry declares a whole pin for each architecture that runs a lane with the pinned Quint, and the two
/// are of one release.
#[test]
fn the_declaration_holds_a_node_pin_for_each_architecture() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../verification/quint/expected.json");
    let archives = ["x86_64", "aarch64"].map(|machine| {
        let registry = quint_registry(path.as_os_str(), machine).expect(machine);
        let archives = quint_archives_of(&registry).expect(machine);
        let line = archives.lines().nth(1).expect("Node.js is the second");
        let (_, url) = line.rsplit_once(' ').expect("a URL ends the line");
        url.replace("-linux-x64.", "-")
            .replace("-linux-arm64.", "-")
    });
    assert_eq!(archives[0], archives[1]);
}
