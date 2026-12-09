#![cfg(target_os = "linux")]
//! The tools binary that Cargo built runs each command of `scan-tag-compare` in the checkout, with
//! the lane's variables in its environment: `select`, `identity`, `scan`, `judge`, `derive` and
//! `callers-gaps` over an AArch64 image of the two declared sites, a disassembler stand-in that
//! prints each site's committed fixture, and the declared callers' recorded run; then `limits`, `-h`
//! and an unreadable input.

use std::fs;
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kestrike_tools::json::{self, Value};
use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

mod command;
mod recorder;
mod replay;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const CALLER: &str =
    "net::tag_compare_tests::the_tag_callers_decide_equal_tags_and_every_mismatch_position";

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// `Scratch` owns a directory made under the scratch root and removes its tree on drop.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `script` writes an executable through a writer child, which holds the file's one writable
/// descriptor; `script` returns once that child has exited.
fn script(path: &Path, text: &str) {
    let mut writer = Command::new("/bin/sh")
        .args([
            "-c",
            r#"set -C; /bin/cat > "$1" && /bin/chmod 700 "$1""#,
            "sh",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the writer starts");
    let sent = writer
        .stdin
        .take()
        .expect("the writer's input is piped")
        .write_all(text.as_bytes());
    let status = writer.wait().expect("the writer ends");
    assert!(sent.is_ok() && status.success(), "{}", path.display());
}

fn section(kind: u32, flags: u64, addr: u64, at: u64, size: u64, link: u32, entry: u64) -> Vec<u8> {
    let mut header = vec![0; 4];
    header.extend(kind.to_le_bytes());
    for field in [flags, addr, at, size] {
        header.extend(field.to_le_bytes());
    }
    header.extend(link.to_le_bytes());
    header.extend(0u32.to_le_bytes());
    header.extend(8u64.to_le_bytes());
    header.extend(entry.to_le_bytes());
    header
}

/// `image` is an AArch64 shared object whose text section at 0x1000 holds each declared site's
/// symbol over 16 bytes of zeros, `tag_compare_decision` first.
fn image() -> Vec<u8> {
    let text = vec![0u8; 32];
    let mut strings = b"\0".to_vec();
    let mut symbols = vec![0u8; 24];
    for (at, name) in ["tag_compare_decision", "tag_compare_early_return"]
        .iter()
        .enumerate()
    {
        symbols.extend(u32::try_from(strings.len()).unwrap().to_le_bytes());
        symbols.extend([2, 0]);
        symbols.extend(1u16.to_le_bytes());
        symbols.extend((0x1000 + 16 * at as u64).to_le_bytes());
        symbols.extend(16u64.to_le_bytes());
        strings.extend(name.as_bytes());
        strings.push(0);
    }
    let (text_at, symbols_at) = (64u64, 64 + text.len() as u64);
    let strings_at = symbols_at + symbols.len() as u64;
    let headers_at = strings_at + strings.len() as u64;
    let mut out = vec![0x7f, b'E', b'L', b'F', 2, 1, 1];
    out.resize(16, 0);
    out.extend(3u16.to_le_bytes());
    out.extend(183u16.to_le_bytes());
    out.resize(40, 0);
    out.extend(headers_at.to_le_bytes());
    out.resize(58, 0);
    out.extend(64u16.to_le_bytes());
    out.extend(4u16.to_le_bytes());
    out.resize(64, 0);
    out.extend(&text);
    out.extend(&symbols);
    out.extend(&strings);
    out.extend(vec![0; 64]);
    out.extend(section(1, 0x6, 0x1000, text_at, 32, 0, 0));
    out.extend(section(2, 0, 0, symbols_at, symbols.len() as u64, 3, 24));
    out.extend(section(3, 0, 0, strings_at, strings.len() as u64, 0, 0));
    out
}

struct Ran {
    code: Option<i32>,
    out: String,
    err: String,
}

fn ran(args: &[&str]) -> Ran {
    let mut command = Command::new(BINARY);
    command
        .arg(tree())
        .arg("scan-tag-compare")
        .args(args)
        .env_clear()
        .stdin(Stdio::null());
    for (name, value) in std::env::vars_os() {
        let bytes = name.as_encoded_bytes();
        if !bytes.starts_with(b"CARGO_PROFILE_") && !bytes.starts_with(b"GITHUB_") {
            command.env(name, value);
        }
    }
    command.envs([
        ("CARGO_PROFILE_RELEASE_LTO", "false"),
        ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "16"),
        (
            "RUSTFLAGS",
            "-C symbol-mangling-version=v0 -C target-feature=+lse",
        ),
        ("GITHUB_RUN_ID", "4243"),
        ("GITHUB_RUN_ATTEMPT", "1"),
        ("GITHUB_JOB", "tag-compare-aarch64"),
    ]);
    let output = command.output().expect("the binary starts");
    Ran {
        code: output.status.code(),
        out: String::from_utf8(output.stdout).expect("standard output is UTF-8"),
        err: String::from_utf8(output.stderr).expect("standard error is UTF-8"),
    }
}

fn read(path: &Path) -> Value {
    json::parse(&fs::read_to_string(path).expect("the document reads")).expect("a JSON document")
}

fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    let Value::Object(object) = value else {
        panic!("an object: {value:?}")
    };
    object.get(key).unwrap_or_else(|| panic!("no {key}"))
}

#[test]
fn each_command_runs_in_the_built_binary_on_the_lane_s_evidence() {
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let scratch = Scratch(make_temp_dir("scan-tag-compare-", &root).expect("the scratch is made"));
    let evidence = scratch.0.join("evidence");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&evidence)
        .expect("the evidence directory is made");
    let executable = scratch.0.join("kestrike-0000000000000002");
    fs::write(&executable, image()).expect("the image is written");
    let fixtures = tree().join("verification/tag-compare/fixtures");
    let objdump = scratch.0.join("objdump");
    script(
        &objdump,
        &format!(
            "#!/bin/sh\n[ \"$1\" != --version ] || {{ echo 'LLVM version 22.1.8'; exit 0; }}\n\
             case \"$*\" in *--start-address=0x1000*) exec /bin/cat '{0}/aarch64-decision.txt' ;; esac\n\
             exec /bin/cat '{0}/aarch64-early-return.txt'\n",
            fixtures.display()
        ),
    );
    let profile = r#"{"opt_level": "3", "debuginfo": 0, "debug_assertions": false, "test": true}"#;
    let build = evidence.join("build.json");
    fs::write(
        &build,
        format!(
            "{{\"reason\": \"compiler-artifact\", \"executable\": \"{}\", \"profile\": {profile}, \
             \"target\": {{\"name\": \"kestrike\", \"kind\": [\"lib\"]}}}}\n",
            executable.display()
        ),
    )
    .expect("the build messages are written");
    fs::write(evidence.join("pins.txt"), "- pin\n").expect("the pins are written");
    fs::write(
        evidence.join("callers.txt"),
        format!(
            "test {CALLER} ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured\n"
        ),
    )
    .expect("the callers' run is written");
    fs::write(evidence.join("exit.txt"), "0\n").expect("the callers' exit is written");
    let path = |name: &str| evidence.join(name).display().to_string();

    let selected = ran(&["select", "--cargo-json", &path("build.json")]);
    assert_eq!(
        (selected.code, selected.out),
        (Some(0), format!("{}\n", executable.display()))
    );

    let identity = ran(&[
        "identity",
        "--cargo-json",
        &path("build.json"),
        "--target-features",
        "neon,aes,lse",
        "--pins",
        &path("pins.txt"),
        "--output",
        &path("identity.json"),
    ]);
    assert_eq!(identity.code, Some(0), "{}", identity.err);
    let record = read(&evidence.join("identity.json"));
    assert_eq!(
        json::text(member(&record, "ci")),
        r#"{"GITHUB_RUN_ID":"4243","GITHUB_RUN_ATTEMPT":"1","GITHUB_JOB":"tag-compare-aarch64"}"#
    );
    assert_eq!(
        json::text(member(&record, "profile_env")),
        r#"{"CARGO_PROFILE_RELEASE_CODEGEN_UNITS":"16","CARGO_PROFILE_RELEASE_LTO":"false"}"#
    );
    assert_eq!(
        json::text(member(&record, "rustflags")),
        r#""-C symbol-mangling-version=v0 -C target-feature=+lse""#
    );
    assert_eq!(
        json::text(member(&record, "target_features")),
        r#"["neon","aes","lse"]"#
    );
    assert_eq!(
        fs::read_to_string(evidence.join("identity.json")).unwrap(),
        format!("{}\n", json::indented_in_order(&record))
    );

    let objdump = objdump.display().to_string();
    let scanned = ran(&[
        "scan",
        "--executable",
        &executable.display().to_string(),
        "--evidence",
        &path(""),
        "--objdump",
        &objdump,
        "--demangler",
        "/bin/cat",
    ]);
    assert_eq!(scanned.code, Some(0), "{}", scanned.err);
    assert!(
        scanned
            .err
            .starts_with("scan-tag-compare: tag-decision: pass, expected pass\n"),
        "{}",
        scanned.err
    );
    assert_eq!(
        member(&read(&evidence.join("report.json")), "credited"),
        &Value::Bool(true)
    );

    let judged = ran(&["judge", "--evidence", &path("")]);
    assert_eq!(
        (judged.code, judged.err.as_str()),
        (Some(0), scanned.err.as_str())
    );
    let receipt = read(&evidence.join("receipt.json"));
    assert_eq!(json::text(member(&receipt, "completion")), r#""completed""#);

    let revision = json::text(member(&record, "revision"));
    let revision = revision.trim_matches('"');
    let derived = ran(&["derive", "--evidence", &path(""), "--revision", revision]);
    assert_eq!((derived.code, derived.err.as_str()), (Some(0), ""));
    let document = json::parse(&derived.out).expect("derive prints one JSON document");
    assert_eq!(
        json::indented_by_nonfinite(member(&document, "report"), 2) + "\n",
        fs::read_to_string(evidence.join("report.json")).unwrap()
    );

    let gaps = ran(&[
        "callers-gaps",
        "--evidence",
        &path(""),
        "--",
        CALLER,
        "other",
    ]);
    assert_eq!(gaps.code, Some(0));
    assert_eq!(
        gaps.out,
        "[\"no ok line for other\",\"the callers' run does not report 2 passed, 0 failed, 0 ignored\"]\n"
    );

    let limits = ran(&["limits"]);
    assert_eq!((limits.code, limits.out.lines().count()), (Some(0), 6));
    let help = ran(&["-h"]);
    assert_eq!(help.code, Some(0));
    assert!(
        help.out.starts_with("usage: scan-tag-compare [-h]"),
        "{}",
        help.out
    );
    let unread = ran(&["select", "--cargo-json", &path("absent.json")]);
    assert_eq!(unread.code, Some(2));
    assert!(
        unread
            .err
            .starts_with("scan-tag-compare: refused: [Errno 2] No such file or directory: "),
        "{}",
        unread.err
    );
}
