use std::env::consts::ARCH;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

use super::command::answer_for;
use super::{USAGE, answer};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::replay;

/// Each recorded row holds what an inline program of the lane script printed under Python
/// 3.9.25 for an inventory, a registry or a build's messages, and the tool's word for the same
/// read gives the same bytes and the same exit code.
#[test]
fn each_recorded_read_gives_the_program_s_output_and_exit_code() {
    replay(include_str!("recorded.json"), |row| {
        let inventory = row.dir.join("scripts/test-inventory.json");
        answer_for(&row.words(), inventory.as_os_str(), "x86_64")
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

/// The four lines that the lane fetches by and the name of its cache entry are those of the host's
/// architecture, and this host's are what the lane's word prints here. The digests are the publishers'
/// own. A third architecture ends ahead of a line. Where the registry leaves out an archive, the lines
/// ahead of it stand before the refusal, and none names the other architecture's archive.
#[test]
fn each_architecture_takes_its_own_archives_and_no_other_is_taken_in_their_place() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let declared = top.join("verification/quint/expected.json");
    let asked = |word: &str, registry: &Path, architecture: &str| {
        let args = [OsString::from(word), registry.into()];
        answer_for(&args, OsStr::new("absent.json"), architecture)
    };
    let shared = "38202a8c4ebe-530a8d6bc255-141e051fd5ef\n";
    let java = "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.12.1%2B1/OpenJDK21U-jdk";
    let node = "https://nodejs.org/dist/v24.24.0/node-v24.24.0-linux";
    for (architecture, named, jdk, program) in [
        (
            "x86_64",
            "ce79869e1307-e18f625c5909",
            format!(
                "jdk.tar.gz ce79869e1307ed8ee1e2baa86a412b1eb5b75d10a01006d788a6f968bcfaee94 {java}_x64_linux_hotspot_21.0.12.1_1.tar.gz"
            ),
            format!(
                "node.tar.xz e18f625c59096773a08eabc889e41a9b44a265478ca3ad36441b66f8216dde17 {node}-x64.tar.xz"
            ),
        ),
        (
            "aarch64",
            "23e37e026f12-1d72b6c0f94b",
            format!(
                "jdk.tar.gz 23e37e026f12f3e706f18938ff611db3032d075b09d0879a25d06718c773e223 {java}_aarch64_linux_hotspot_21.0.12.1_1.tar.gz"
            ),
            format!(
                "node.tar.xz 1d72b6c0f94bed300f455af7a57c373b1b899cf6768c51176b336a200db5de31 {node}-arm64.tar.xz"
            ),
        ),
    ] {
        let prefix = asked("quint-prefix", &declared, architecture);
        assert_eq!(prefix, Ok(format!("{named}-{shared}")));
        let archives = asked("quint-archives", &declared, architecture).expect("four archives");
        let lines: Vec<&str> = archives.lines().collect();
        assert_eq!(lines[..2], [jdk.as_str(), program.as_str()]);
        assert_eq!(lines.len(), 4, "{archives}");
        assert!(lines[2].starts_with("apalache.tgz 38202a8c4ebe"));
        assert!(lines[3].starts_with("quint.tgz 530a8d6bc255"));
        if architecture == ARCH {
            let printed = |word: &str| {
                let args = [OsString::from(word), declared.clone().into()];
                answer(&args, OsStr::new("absent.json"))
            };
            assert_eq!(printed("quint-prefix"), Ok(format!("{named}-{shared}")));
            let lines = printed("quint-archives").expect("four archives");
            assert!(lines.starts_with(&format!("{jdk}\n{program}\n")), "{lines}");
        }
    }
    let scratch = Scratch::new("lane-read-architecture");
    let text = fs::read_to_string(&declared).expect("the declaration");
    let mut parsed = json::parse(&text).expect("the declaration's JSON");
    let Value::Object(tools) = &mut parsed else {
        panic!("the declaration is an object");
    };
    let Some(Value::Object(node)) = tools.get_mut("node") else {
        panic!("the declaration names Node.js");
    };
    assert!(node.remove("aarch64").is_some());
    let lacking = scratch.0.join("expected.json");
    fs::write(&lacking, json::text(&parsed)).expect("a declaration");
    for word in ["quint-prefix", "quint-archives"] {
        let third =
            "the pinned tools are declared for x86_64 and aarch64, and this host is riscv64";
        let refused = asked(word, &declared, "riscv64");
        assert_eq!(refused, Err(Stop::refused(third)), "{word}");
        let refused = asked(word, &lacking, "aarch64").expect_err("no archive of Node.js");
        let refused = format!("{refused:?}");
        assert!(refused.contains("aarch64"), "{refused}");
        let ahead = refused.contains("jdk.tar.gz 23e37e026f12");
        assert_eq!(ahead, word == "quint-archives", "{refused}");
        assert!(!refused.contains("ce79869e1307"), "{refused}");
        assert!(asked(word, &lacking, "x86_64").is_ok(), "{word}");
    }
}

/// The TLC tools' JDK is the host's own as well: its URL, its sum and its part of the cache entry's name.
/// The jar is one for both, and a third architecture ends ahead of a line.
#[test]
fn the_tlc_tools_take_the_jdk_of_the_host_s_own_architecture() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let declared = top.join("verification/tlc/expected.json");
    let asked = |word: &str, architecture: &str| {
        let args = [OsString::from(word), declared.clone().into()];
        answer_for(&args, OsStr::new("absent.json"), architecture)
    };
    let jar = "660e7b331afbf57249801377f8352d12d953c838bf94e1dedd6b4c42bc6766c8";
    for (architecture, archive, sum) in [
        (
            "x86_64",
            "jdk_x64_linux",
            "ce79869e1307ed8ee1e2baa86a412b1eb5b75d10a01006d788a6f968bcfaee94",
        ),
        (
            "aarch64",
            "jdk_aarch64_linux",
            "23e37e026f12f3e706f18938ff611db3032d075b09d0879a25d06718c773e223",
        ),
    ] {
        let urls = asked("tlc-urls", architecture).expect("two URLs");
        let java = urls.split(' ').next().expect("the JDK's URL");
        let file = format!("/OpenJDK21U-{archive}_hotspot_21.0.12.1_1.tar.gz");
        assert!(java.ends_with(&file), "{architecture}: {urls}");
        let sums = format!("{sum} jdk.tar.gz\n{jar} tla2tools.jar\n");
        assert_eq!(asked("tlc-digests", architecture), Ok(sums.clone()));
        let entry = format!("{}-{}\n", &sum[..16], &jar[..16]);
        assert_eq!(asked("tlc-prefix", architecture), Ok(entry.clone()));
        if architecture == ARCH {
            for (word, lines) in [
                ("tlc-urls", urls),
                ("tlc-digests", sums),
                ("tlc-prefix", entry),
            ] {
                let args = [OsString::from(word), declared.clone().into()];
                assert_eq!(
                    answer(&args, OsStr::new("absent.json")),
                    Ok(lines),
                    "{word}"
                );
            }
        }
    }
    for word in ["tlc-urls", "tlc-digests", "tlc-prefix"] {
        let third =
            "the pinned tools are declared for x86_64 and aarch64, and this host is riscv64";
        let refused = asked(word, "riscv64");
        assert_eq!(refused, Err(Stop::refused(third)), "{word}");
    }
}
