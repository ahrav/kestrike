//! The cases run [`command`] in this process on images of the barrier cases' builder, with stand-in
//! demanglers that the cases write as POSIX `sh` scripts and name by their whole path, and read back
//! each file a command writes. `judge` reads the declaration under a scratch top that holds the cases'
//! two sites.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
use std::path::PathBuf;
use std::process::Command;

use super::super::test_support::{ISH, ISHLD, NOP, Planted, RET, Shape, elf};
use super::command;
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::python;

const SITES: &str = r#"{"sites": [{"site": "begin", "symbol": "begin", "order": "release"},
    {"site": "run", "symbol": "run", "order": "acquire"}]}"#;
const COPY: &str =
    "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'stand-in 1.0'; exit 0; fi\nexec cat\n";

/// One case's scratch directory: a top that holds the declaration of [`SITES`] where `judge` reads it,
/// the stand-in demangler `copy`, and the files the case plants.
struct Case(Scratch);

impl Case {
    fn new(label: &str) -> Self {
        let case = Self(Scratch::new(label));
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(case.path("verification/barriers"))
            .expect("the declaration's directory is made");
        case.plant("verification/barriers/expected.json", SITES.as_bytes());
        case.plant("decl.json", SITES.as_bytes());
        script(&case.path("copy"), COPY);
        case
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.0.join(name)
    }

    fn arg(&self, name: &str) -> String {
        self.path(name)
            .to_str()
            .expect("a scratch path is UTF-8")
            .to_owned()
    }

    /// Writes `bytes` to a new file `name`, created exclusively at mode 0600.
    fn plant(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path(name);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .expect("the planted file is new");
        file.write_all(bytes)
            .expect("the planted file takes its bytes");
        path
    }

    fn run(&self, args: &[&str]) -> (u8, String, String) {
        self.run_in(&environ(&[]), args)
    }

    fn run_in(&self, environ: &Environ, args: &[&str]) -> (u8, String, String) {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = command(&self.0.0, &args, environ, &mut out, &mut err);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("a stream is UTF-8");
        (exit, text(out), text(err))
    }

    /// `scanned` runs `scan` on the image `x` with the stand-in `demangler`, the declaration of
    /// [`SITES`], the report `r.json`, and the extents record `e.json`, and appends `extra` after
    /// these arguments.
    fn scanned(&self, image: &[u8], demangler: &str, extra: &[&str]) -> (u8, String, String) {
        self.plant("x", image);
        let (x, r, e, d) = (
            self.arg("x"),
            self.arg("r.json"),
            self.arg("e.json"),
            self.arg("decl.json"),
        );
        let demangler = self.arg(demangler);
        let mut args = vec![
            "scan",
            "--executable",
            &x,
            "--output",
            &r,
            "--declaration",
            &d,
            "--demangler",
            &demangler,
            "--extents",
            &e,
        ];
        args.extend_from_slice(extra);
        self.run(&args)
    }

    fn document(&self, name: &str) -> Option<Value> {
        let text = fs::read_to_string(self.path(name)).ok()?;
        Some(json::parse(&text).expect("a written document is JSON"))
    }
}

fn environ(extra: &[(&str, &str)]) -> Environ {
    let mut environ: Environ = vec![("PATH".into(), std::env::var_os("PATH").unwrap_or_default())];
    environ.extend(
        extra
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into())),
    );
    environ
}

fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("{key} in {value:?}")),
        other => panic!("an object, not {other:?}"),
    }
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a text"),
        other => panic!("a text, not {other:?}"),
    }
}

fn verdicts(report: &Value) -> Vec<String> {
    let Value::Array(entries) = member(report, "sites") else {
        panic!("the report's sites are a list")
    };
    entries
        .iter()
        .map(|entry| text(member(entry, "verdict")).to_owned())
        .collect()
}

fn credited_image() -> Vec<u8> {
    elf(
        &[
            Planted::new("begin", &[NOP, ISH, RET]),
            Planted::new("run", &[ISHLD, RET]),
        ],
        Shape::default(),
    )
}

/// A scan whose every site holds a sufficient barrier exits 0 with a line for each site, writes the
/// report with the image's digest and the demangler's version, and writes an extents record that
/// `judge` turns back into the report's sites and credit.
#[test]
fn a_credited_scan_writes_a_report_and_an_extents_record_that_judges_to_it() {
    let case = Case::new("barrier-credited");
    let image = credited_image();
    let (exit, out, err) = case.scanned(&image, "copy", &[]);
    assert_eq!(
        (exit, out.as_str(), err.as_str()),
        (
            0,
            "",
            "scan-barriers: begin: pass\nscan-barriers: run: pass\n"
        )
    );
    let report = case.document("r.json").expect("the report is written");
    assert_eq!(text(member(&report, "sha256")), python::hexdigest(&image));
    assert_eq!(member(&report, "credited"), &Value::Bool(true));
    assert_eq!(verdicts(&report), ["pass", "pass"]);
    let version = member(member(&report, "demangler"), "version");
    assert_eq!(version, &json::parse(r#"["stand-in 1.0"]"#).unwrap());
    let extents = case.arg("e.json");
    let (exit, out, err) = case.run(&["judge", "--extents", &extents]);
    assert_eq!((exit, err.as_str()), (0, ""));
    let judged = json::parse(&out).expect("judge prints one JSON document");
    for key in ["credited", "sha256", "sites", "machine"] {
        let sorted = |document: &Value| json::text_sorted(member(document, key));
        assert_eq!(sorted(&judged), sorted(&report), "{key}");
    }
}

/// When a site lacks a sufficient barrier, `scan` exits 1 and names the missing order on that site's
/// stderr line; the scan writes the report and the extents record.
#[test]
fn a_site_without_a_sufficient_barrier_exits_1_with_its_reason() {
    let case = Case::new("barrier-missing");
    let image = elf(
        &[Planted::new("begin", &[ISH]), Planted::new("run", &[NOP])],
        Shape::default(),
    );
    let (exit, _, err) = case.scanned(&image, "copy", &[]);
    assert_eq!(
        (exit, err.as_str()),
        (
            1,
            "scan-barriers: begin: pass\nscan-barriers: run: fail (no acquire barrier among 0 DMB words)\n"
        )
    );
    let report = case.document("r.json").expect("the report is written");
    assert_eq!(verdicts(&report), ["pass", "fail"]);
    assert_eq!(member(&report, "credited"), &Value::Bool(false));
    assert!(case.document("e.json").is_some());
}

#[test]
fn an_executable_refused_before_its_extents_exits_2_with_a_report_and_no_extents() {
    let image = credited_image();
    let digest = python::hexdigest(&image);
    let cases: [(&str, &[u8], &str, &str, &str); 6] = [
        ("not elf", b"MZ", "copy", "", "not an ELF file"),
        (
            "other digest",
            &image,
            "copy",
            r#"{"sha256": "00"}"#,
            "the build identity hashed 00, ",
        ),
        (
            "absent demangler",
            &image,
            "absent",
            "",
            "[Errno 2] No such file or directory: ",
        ),
        (
            "failing demangler",
            &image,
            "exit1",
            "",
            "returned non-zero exit status 1.",
        ),
        (
            "dropping demangler",
            &image,
            "drop",
            "",
            "the demangler returned 1 names for 2",
        ),
        (
            "unreadable",
            b"",
            "copy",
            "",
            "unreadable executable: [Errno 2] No such file or directory",
        ),
    ];
    for (label, bytes, demangler, identity, reason) in cases {
        let case = Case::new("barrier-refused");
        script(&case.path("exit1"), "#!/bin/sh\ncat >/dev/null\nexit 1\n");
        script(&case.path("drop"), "#!/bin/sh\ntail -n +2\n");
        let mut extra = Vec::new();
        let id = case.arg("id.json");
        if !identity.is_empty() {
            case.plant("id.json", identity.as_bytes());
            extra = vec!["--identity", id.as_str()];
        }
        let (exit, _, err) = if label == "unreadable" {
            let (r, e, d) = (
                case.arg("r.json"),
                case.arg("e.json"),
                case.arg("decl.json"),
            );
            let missing = case.arg("missing");
            case.run(&[
                "scan",
                "--executable",
                &missing,
                "--output",
                &r,
                "--declaration",
                &d,
                "--extents",
                &e,
            ])
        } else {
            case.scanned(bytes, demangler, &extra)
        };
        assert_eq!(exit, 2, "{label}: {err}");
        assert!(
            err.starts_with("scan-barriers: refused: ") && err.contains(reason),
            "{label}: {err}"
        );
        let report = case.document("r.json").expect("the report is written");
        assert!(text(member(&report, "reason")).contains(reason), "{label}");
        assert_eq!(member(&report, "credited"), &Value::Bool(false), "{label}");
        assert!(!case.path("e.json").exists(), "{label}");
    }
    let case = Case::new("barrier-identity");
    case.plant("id.json", format!(r#"{{"sha256": "{digest}"}}"#).as_bytes());
    let id = case.arg("id.json");
    assert_eq!(case.scanned(&image, "copy", &["--identity", &id]).0, 0);
    let case = Case::new("barrier-suffix");
    script(&case.path("suffix"), "#!/bin/sh\nsed 's/$/ (.llvm.7)/'\n");
    assert_eq!(case.scanned(&image, "suffix", &[]).0, 0);
}

/// The scan writes the extents record before the report. If the report path is a symlink or passes
/// through one, the scan exits with status 2 and leaves the extents record; if the extents path is a
/// symlink, the scan exits with status 2 before writing the report. The control arm writes both.
#[test]
fn a_write_to_a_link_or_under_a_linked_directory_is_refused_and_the_target_kept() {
    let image = credited_image();
    for (output, extents, reported) in [
        ("target-link", "e.json", false),
        ("r.json", "target-link", false),
        ("linked/r.json", "e.json", false),
        ("r.json", "e.json", true),
    ] {
        let case = Case::new("barrier-link");
        case.plant("target", b"kept\n");
        DirBuilder::new()
            .mode(0o700)
            .create(case.path("real"))
            .unwrap();
        symlink(case.path("real"), case.path("linked")).unwrap();
        symlink(case.path("target"), case.path("target-link")).unwrap();
        case.plant("x", &image);
        let (x, o, e, d, c) = (
            case.arg("x"),
            case.arg(output),
            case.arg(extents),
            case.arg("decl.json"),
            case.arg("copy"),
        );
        let (exit, _, err) = case.run(&[
            "scan",
            "--executable",
            &x,
            "--output",
            &o,
            "--declaration",
            &d,
            "--demangler",
            &c,
            "--extents",
            &e,
        ]);
        assert_eq!(
            exit,
            if reported { 0 } else { 2 },
            "{output} {extents}: {err}"
        );
        assert_eq!(fs::read(case.path("target")).unwrap(), b"kept\n");
        assert_eq!(fs::read_dir(case.path("real")).unwrap().count(), 0);
        assert_eq!(
            case.path("e.json").exists(),
            extents == "e.json",
            "{output}"
        );
        assert_eq!(case.path("r.json").exists(), reported, "{output} {extents}");
        if !reported {
            assert!(
                err.contains("a symbolic link") || err.contains("not a regular file"),
                "{err}"
            );
        }
    }
}

fn judged(case: &Case, name: &str) -> (u8, Value) {
    let path = case.arg(name);
    let (exit, out, err) = case.run(&["judge", "--extents", &path]);
    assert_eq!(err, "", "{name}");
    (
        exit,
        json::parse(&out).expect("judge prints one JSON document"),
    )
}

/// `judge` exits 1 with `unread` for an absent file, a directory, invalid UTF-8, or invalid JSON.
/// `malformed` pairs `ValueError` with `sentence` for `x86_64`, `AttributeError` with `statement` for
/// a list, and `ValueError` with `statement` for a nonhexadecimal word. For a refused site, `judge`
/// exits 0, sets `credited` to false, preserves `sha256` and `machine`, and reports two `refused`
/// verdicts. `judge` exits 2 with `refused` when the committed declaration contains an empty `sites`
/// list.
#[test]
fn judge_prints_one_document_for_each_outcome() {
    let case = Case::new("barrier-judge");
    DirBuilder::new()
        .mode(0o700)
        .create(case.path("dir.json"))
        .unwrap();
    case.plant("bytes.json", b"\xff");
    case.plant("brace.json", b"{");
    case.plant("list.json", b"[]");
    let digest = "e".repeat(64);
    case.plant(
        "x86.json",
        format!(r#"{{"machine": "x86_64", "sha256": "{digest}", "sites": {{}}}}"#).as_bytes(),
    );
    let word = r#"{"address": "0x1000", "size": 4, "words": ["x"], "calls": []}"#;
    let record = |begin: &str| {
        format!(r#"{{"machine": "aarch64", "sha256": "{digest}", "sites": {{"begin": {begin}}}}}"#)
    };
    case.plant("word.json", record(word).as_bytes());
    case.plant(
        "refused.json",
        record(r#"{"refused": "zero size"}"#).as_bytes(),
    );
    let missing = case.path("missing.json").display().to_string();
    let (exit, document) = judged(&case, "missing.json");
    let unread = format!("unreadable {missing}: [Errno 2] No such file or directory: '{missing}'");
    assert_eq!(
        (exit, text(member(&document, "unread"))),
        (1, unread.as_str())
    );
    for name in ["dir.json", "bytes.json", "brace.json"] {
        let (exit, document) = judged(&case, name);
        assert_eq!(exit, 1, "{name}");
        assert!(
            text(member(&document, "unread")).starts_with("unreadable "),
            "{name}"
        );
    }
    for (name, class, key) in [
        ("x86.json", "ValueError", "sentence"),
        ("list.json", "AttributeError", "statement"),
        ("word.json", "ValueError", "statement"),
    ] {
        let (exit, document) = judged(&case, name);
        let malformed = member(&document, "malformed");
        assert_eq!(
            (exit, text(member(malformed, "class"))),
            (1, class),
            "{name}"
        );
        member(malformed, key);
    }
    let (exit, document) = judged(&case, "refused.json");
    assert_eq!(exit, 0);
    assert_eq!(member(&document, "credited"), &Value::Bool(false));
    assert_eq!(text(member(&document, "sha256")), digest);
    assert_eq!(text(member(&document, "machine")), "aarch64");
    assert_eq!(verdicts(&document), ["refused", "refused"]);
    fs::write(
        case.path("verification/barriers/expected.json"),
        br#"{"sites": []}"#,
    )
    .unwrap();
    let (exit, document) = judged(&case, "refused.json");
    assert_eq!(exit, 2);
    assert!(text(member(&document, "refused")).starts_with("the declaration needs sites"));
}

/// When `--demangler` contains only a space, `scan` exits 1, writes one diagnostic line to stderr,
/// and leaves `r.json` absent. When a declared site's `order` is a list, `judge` exits 1, identifies
/// the site on stderr, and leaves stdout empty.
#[test]
fn a_fault_ends_the_command_with_exit_1_and_one_line() {
    let case = Case::new("barrier-fault");
    let image = credited_image();
    case.plant("x", &image);
    let (x, r, d) = (case.arg("x"), case.arg("r.json"), case.arg("decl.json"));
    let (exit, _, err) = case.run(&[
        "scan",
        "--executable",
        &x,
        "--output",
        &r,
        "--declaration",
        &d,
        "--demangler",
        " ",
    ]);
    assert_eq!(
        (exit, err.as_str()),
        (1, "scan-barriers: the demangler names no command word\n")
    );
    assert!(!case.path("r.json").exists());
    let order = br#"{"sites": [{"site": "a", "symbol": "s", "order": []}]}"#;
    fs::write(case.path("verification/barriers/expected.json"), order).unwrap();
    let (exit, out, err) = case.run(&["judge", "--extents", &x]);
    assert_eq!((exit, out.as_str()), (1, ""));
    assert!(
        err.starts_with("scan-barriers: the order of the declared site 'a' is a list"),
        "{err}"
    );
}

/// `identity` records the selected executable's path and SHA-256 digest alongside the CI run ID,
/// attempt, and job. `revision` records the checkout's `HEAD` commit. `identity` refuses the build if
/// `CARGO_PROFILE_DEV_LTO` is unset or `--target-features` is empty, and writes no file then.
#[test]
fn identity_writes_the_selected_build_under_the_lane_s_variables() {
    let case = Case::new("barrier-identity-command");
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .arg("-C")
            .arg(&case.0.0)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", &case.0.0)
            .output()
            .expect("git starts");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.org",
        "commit",
        "-qm",
        "root",
        "--allow-empty",
    ]);
    let revision = git(&["rev-parse", "HEAD"]);
    let executable = case.plant("kestrike-1", b"");
    let message = format!(
        r#"{{"reason": "compiler-artifact", "executable": "{}", "profile": {{"test": true}}, "target": {{"name": "kestrike", "kind": ["lib"]}}}}"#,
        executable.display()
    );
    case.plant("build.json", format!("not json\n{message}\n").as_bytes());
    case.plant("pins.txt", b"- rustc 1.99.0\n");
    let (b, p, o) = (
        case.arg("build.json"),
        case.arg("pins.txt"),
        case.arg("identity.json"),
    );
    let args = [
        "identity",
        "--cargo-json",
        &b,
        "--target-features",
        "neon,lse",
        "--pins",
        &p,
        "--output",
        &o,
    ];
    let lane = [
        ("CARGO_PROFILE_DEV_LTO", "false"),
        ("GITHUB_RUN_ID", "7"),
        ("GITHUB_RUN_ATTEMPT", "1"),
        ("GITHUB_JOB", "barriers"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
    ];
    let (exit, _, err) = case.run_in(&environ(&lane[1..]), &args);
    assert_eq!(
        (exit, err.as_str()),
        (
            2,
            "scan-barriers: refused: the build pins no LTO setting: CARGO_PROFILE_DEV_LTO is unset\n"
        )
    );
    let mut empty = args;
    empty[4] = "";
    let (exit, _, err) = case.run_in(&environ(&lane), &empty);
    assert_eq!(
        (exit, err.as_str()),
        (
            2,
            "scan-barriers: refused: the compiler reported no target features\n"
        )
    );
    assert!(!case.path("identity.json").exists());
    assert_eq!(
        case.run_in(&environ(&lane), &args),
        (0, String::new(), String::new())
    );
    let written = fs::read_to_string(case.path("identity.json")).unwrap();
    let expected = format!(
        "{{\n  \"revision\": \"{revision}\",\n  \"ci\": {{\n    \"GITHUB_RUN_ID\": \"7\",\n    \"GITHUB_RUN_ATTEMPT\": \"1\",\n    \"GITHUB_JOB\": \"barriers\"\n  }},\n  \"executable\": \"{}\",\n  \"sha256\": \"{}\",\n  \"profile\": \"test\",\n  \"cargo_profile\": {{\n    \"test\": true\n  }},\n  \"lto\": \"false\",\n  \"profile_env\": {{\n    \"CARGO_PROFILE_DEV_LTO\": \"false\"\n  }},\n  \"rustflags\": null,\n  \"target_features\": [\n    \"neon\",\n    \"lse\"\n  ],\n  \"native_build\": [\n    \"- rustc 1.99.0\"\n  ]\n}}\n",
        executable.display(),
        python::hexdigest(b"")
    );
    assert_eq!(written, expected);
}

/// `limits` prints `function-level presence` before `physical clock`; `select` prints the executable
/// path on one line; `-h` prints usage with exit 0; `scan` without its required options exits 2.
#[test]
fn limits_select_help_and_usage_faults() {
    let case = Case::new("barrier-usage");
    let (exit, out, _) = case.run(&["limits"]);
    assert_eq!((exit, out.lines().count()), (0, 2));
    assert!(out.starts_with("function-level presence: ") && out.contains("\nphysical clock: "));
    let executable = case.plant("kestrike-1", b"");
    let message = format!(
        r#"{{"reason": "compiler-artifact", "executable": "{}", "profile": {{"test": true}}, "target": {{"name": "kestrike", "kind": ["lib"]}}}}"#,
        executable.display()
    );
    case.plant(
        "build.json",
        format!("\u{fffd}\r\n{message}\r\n").as_bytes(),
    );
    let build = case.arg("build.json");
    let (exit, out, err) = case.run(&["select", "--cargo-json", &build]);
    assert_eq!(
        (exit, out, err),
        (0, format!("{}\n", executable.display()), String::new())
    );
    let (exit, out, _) = case.run(&["-h"]);
    assert_eq!(exit, 0);
    assert!(out.starts_with("usage: scan-barriers [-h] {limits,select,identity,scan,judge} ...\n"));
    let (exit, _, err) = case.run(&["scan"]);
    assert_eq!(exit, 2);
    assert!(err.ends_with("scan-barriers scan: error: the following arguments are required: --executable, --output\n"), "{err}");
    let (exit, _, err) = case.run(&["select", "--cargo-json", &case.arg("absent.json")]);
    assert_eq!(exit, 2);
    assert!(
        err.starts_with("scan-barriers: refused: [Errno 2] No such file or directory: "),
        "{err}"
    );
}
