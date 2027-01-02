//! The cases run [`command`] in this process on images of the barrier cases' builder and read back
//! each file a command writes. Each case writes its stand-in demanglers as POSIX `sh` scripts into
//! its scratch directory, which [`Case::environ`] puts first on the `PATH` a command gets. `judge`
//! reads the declaration under a scratch top that holds the cases' two sites.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::super::children::{SUFFIXES, tool_version};
use super::super::refusal::End;
use super::super::scan::read_pure;
use super::super::test_support::{ISH, ISHLD, NOP, Planted, RET, Shape, array, elf, get, string};
use super::command;
use crate::environ::Environ;
use crate::fixtures;
use crate::fixtures::tests::script;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::process::{SIGCHLD_IGNORED, refuse_ignored_sigchld};
use crate::python;
use crate::restart::{Start, passes_under, rerun, started_again};
use crate::text::Text;

const SITES: &str = r#"{"sites": [{"site": "begin", "symbol": "begin", "order": "release"},
    {"site": "run", "symbol": "run", "order": "acquire"}]}"#;
/// The head of each stand-in demangler: the answer to `--version`, ahead of a read of standard input.
const VERSION: &str =
    "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'stand-in 1.0'; exit 0; fi\n";

/// A [`Write`] whose every write returns `EFBIG`.
struct Failing;

impl Write for Failing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(libc::EFBIG))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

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
        case.stand_in("copy", "exec cat\n");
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

    fn stand_in(&self, name: &str, body: &str) {
        script(&self.path(name), &format!("{VERSION}{body}"));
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

    /// `PATH` with the scratch directory ahead of the test process's `PATH`, then `extra`.
    fn environ(&self, extra: &[(&str, &str)]) -> Environ {
        let mut path = self.0.0.clone().into_os_string();
        if let Some(rest) = std::env::var_os("PATH") {
            path.push(":");
            path.push(rest);
        }
        let mut environ: Environ = vec![("PATH".into(), path)];
        environ.extend(
            extra
                .iter()
                .map(|(name, value)| ((*name).into(), (*value).into())),
        );
        environ
    }

    fn run(&self, args: &[&str]) -> (u8, String, String) {
        self.run_in(&self.environ(&[]), args)
    }

    fn run_in(&self, environ: &Environ, args: &[&str]) -> (u8, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = self.streams(environ, args, &mut out, &mut err);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("a stream is UTF-8");
        (exit, text(out), text(err))
    }

    fn streams(
        &self,
        environ: &Environ,
        args: &[&str],
        out: &mut dyn Write,
        err: &mut dyn Write,
    ) -> u8 {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        command(&self.0.0, &args, environ, out, err)
    }

    fn scan_args(&self, image: Option<&[u8]>, demangler: &str, extra: &[&str]) -> Vec<String> {
        if let Some(image) = image {
            self.plant("x", image);
        }
        let mut args = vec!["scan".to_owned(), "--executable".to_owned(), self.arg("x")];
        for (option, value) in [
            ("--output", self.arg("r.json")),
            ("--declaration", self.arg("decl.json")),
            ("--demangler", demangler.to_owned()),
            ("--extents", self.arg("e.json")),
        ] {
            args.extend([option.to_owned(), value]);
        }
        args.extend(extra.iter().map(|word| (*word).to_owned()));
        args
    }

    fn scanned(
        &self,
        image: Option<&[u8]>,
        demangler: &str,
        extra: &[&str],
    ) -> (u8, String, String) {
        let args = self.scan_args(image, demangler, extra);
        self.run(&args.iter().map(String::as_str).collect::<Vec<_>>())
    }

    fn document(&self, name: &str) -> Option<Value> {
        let text = fs::read_to_string(self.path(name)).ok()?;
        Some(json::parse(&text).expect("a written document is JSON"))
    }
}

fn verdicts(report: &Value) -> Vec<String> {
    array(get(report, "sites"))
        .iter()
        .map(|entry| string(get(entry, "verdict")).to_owned())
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

fn artifact(path: &Path) -> (String, String) {
    let quoted = json::text(&Value::String(Text::from_os(path.as_os_str())));
    let message = format!(
        r#"{{"reason": "compiler-artifact", "executable": {quoted}, "profile": {{"test": true}}, "target": {{"name": "kestrike", "kind": ["lib"]}}}}"#
    );
    (quoted, message)
}

/// A scan whose every site holds a sufficient barrier exits 0 with a line for each site, writes the
/// report with the image's digest and the demangler's version, and writes an extents record that
/// `judge` turns back into the report's sites and credit.
#[test]
fn a_credited_scan_writes_a_report_and_an_extents_record_that_judges_to_it() {
    let case = Case::new("barrier \"credited\"");
    let image = credited_image();
    let (exit, out, err) = case.scanned(Some(&image), "copy", &[]);
    assert_eq!(
        (exit, out.as_str(), err.as_str()),
        (
            0,
            "",
            "scan-barriers: begin: pass\nscan-barriers: run: pass\n"
        )
    );
    let report = case.document("r.json").expect("the report is written");
    assert_eq!(string(get(&report, "sha256")), python::hexdigest(&image));
    assert_eq!(get(&report, "credited"), &Value::Bool(true));
    assert_eq!(verdicts(&report), ["pass", "pass"]);
    let demangler = get(&report, "demangler");
    assert_eq!(
        (get(demangler, "command"), get(demangler, "version")),
        (
            &json::parse(r#"["copy"]"#).unwrap(),
            &json::parse(r#"["stand-in 1.0"]"#).unwrap()
        )
    );
    let extents = case.arg("e.json");
    let (exit, out, err) = case.run(&["judge", "--extents", &extents]);
    assert_eq!((exit, err.as_str()), (0, ""));
    let judged = json::parse(&out).expect("judge prints one JSON document");
    for key in ["credited", "sha256", "sites", "machine"] {
        let sorted = |document: &Value| json::text_sorted(get(document, key));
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
    let (exit, _, err) = case.scanned(Some(&image), "copy", &[]);
    assert_eq!(
        (exit, err.as_str()),
        (
            1,
            "scan-barriers: begin: pass\nscan-barriers: run: fail (no acquire barrier among 0 DMB words)\n"
        )
    );
    let report = case.document("r.json").expect("the report is written");
    assert_eq!(verdicts(&report), ["pass", "fail"]);
    assert_eq!(get(&report, "credited"), &Value::Bool(false));
    assert!(case.document("e.json").is_some());
}

/// U+0663 is a decimal digit of Unicode 13.0 and U+11F50 one of a later version.
#[test]
fn the_suffix_pattern_strips_digits_of_unicode_13_and_keeps_later_ones() {
    for (name, stripped) in [
        ("begin (.llvm.7) (.llvm.\u{663}1)", "begin"),
        ("begin (.llvm.\u{11f50})", "begin (.llvm.\u{11f50})"),
        ("a::b::h0123456789abcdef", "a::b"),
        ("a::b::h0123456789ABCDEF", "a::b::h0123456789ABCDEF"),
        ("a::h0123456789abcdef (.llvm.7)", "a::h0123456789abcdef"),
    ] {
        assert_eq!(SUFFIXES.replace_all(name, ""), stripped, "{name}");
    }
    let case = Case::new("barrier-later-digit");
    case.stand_in("later", "sed 's/$/ (.llvm.\u{11f50})/'\n");
    let (exit, _, err) = case.scanned(Some(&credited_image()), "later", &[]);
    assert_eq!(exit, 2, "{err}");
    let report = case.document("r.json").expect("the report is written");
    assert_eq!(verdicts(&report), ["refused", "refused"]);
}

/// The test process holds `HELD`, and the environment the case supplies to `command` leaves it out.
/// If `SCAN_CASE_HELD` appears in a stand-in's starting environment, the stand-in inherited it.
const HELD: &str = "SCAN_CASE_HELD";

/// `HELD_START` names the environment variable the child uses to locate its parent's start token.
const HELD_START: &str = "SCAN_CASE_HELD_STARTED";

/// `/proc/$$/environ` records each stand-in's starting environment. If a stand-in inherits the
/// test process's environment, `SCAN_CASE_HELD` survives the supplied overrides and makes the
/// equality check fail. Test threads share one environment, so a test process without [`HELD`]
/// runs the case in a child that [`rerun`] starts with `SCAN_CASE_HELD=held`.
#[test]
fn the_version_query_and_the_demangler_get_exactly_the_given_environment() {
    const NAME: &str = "the_version_query_and_the_demangler_get_exactly_the_given_environment";
    if std::env::var_os(HELD).is_none() {
        let mut launcher = Command::new(std::env::current_exe().expect("the test executable"));
        launcher.env(HELD, "held");
        rerun(launcher, module_path!(), NAME, HELD_START);
        return;
    }
    let claimed = started_again(HELD_START);
    assert_eq!(
        claimed.is_some(),
        std::env::var_os(HELD_START).is_some(),
        "a child of the case claims the start it was given"
    );
    let case = Case::new("barrier-environment");
    let record = "/bin/cat \"/proc/$$/environ\" > \"$0.";
    let text = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then {record}version\"; echo 'stand-in 1.0'; exit 0; fi\n{record}names\"\nexec /bin/cat\n"
    );
    script(&case.path("recording"), &text);
    let args = case.scan_args(Some(&credited_image()), "recording", &[]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let environ = case.environ(&[("SCAN_CASE", "handed on")]);
    let mut supplied: Vec<Vec<u8>> = environ
        .iter()
        .map(|(name, value)| [name.as_bytes(), b"=", value.as_bytes()].concat())
        .collect();
    supplied.sort_unstable();
    assert_eq!(case.run_in(&environ, &args).0, 0);
    for run in ["recording.version", "recording.names"] {
        let recorded = fs::read(case.path(run)).expect("the stand-in recorded its run");
        let block = recorded
            .strip_suffix(&[0])
            .expect("a NUL ends each entry of the recorded environment");
        let mut entries: Vec<&[u8]> = block.split(|byte| *byte == 0).collect();
        entries.sort_unstable();
        let names: Vec<String> = entries
            .iter()
            .map(|entry| {
                let name = entry.split(|byte| *byte == b'=').next().unwrap_or(entry);
                String::from_utf8_lossy(name).into_owned()
            })
            .collect();
        assert!(
            entries == supplied,
            "{run}: the stand-in started with the names {names:?}, and the case supplied {:?}",
            environ.iter().map(|(name, _)| name).collect::<Vec<_>>()
        );
    }
}

type Refused<'a> = (&'a str, Option<&'a [u8]>, &'a str, &'a str, &'a str);

#[test]
fn an_executable_refused_before_its_extents_exits_2_with_a_report_and_no_extents() {
    let image = credited_image();
    let digest = python::hexdigest(&image);
    let cases: [Refused; 7] = [
        ("not elf", Some(b"MZ"), "copy", "", "not an ELF file"),
        (
            "other digest",
            Some(&image),
            "copy",
            r#"{"sha256": "00"}"#,
            "the build identity hashed 00, ",
        ),
        (
            "absent demangler",
            Some(&image),
            "absent-stand-in",
            "",
            "[Errno 2] No such file or directory: ",
        ),
        (
            "failing demangler",
            Some(&image),
            "exit1",
            "",
            "returned non-zero exit status 1.",
        ),
        (
            "killed demangler",
            Some(&image),
            "killed",
            "",
            "died with signal 9.",
        ),
        (
            "dropping demangler",
            Some(&image),
            "drop",
            "",
            "the demangler returned 1 names for 2",
        ),
        (
            "unreadable",
            None,
            "copy",
            "",
            "unreadable executable: [Errno 2] No such file or directory",
        ),
    ];
    for (label, bytes, demangler, identity, reason) in cases {
        let case = Case::new("barrier-refused");
        case.stand_in("exit1", "cat >/dev/null\nexit 1\n");
        case.stand_in("killed", "kill -9 $$\n");
        case.stand_in("drop", "tail -n +2\n");
        let mut extra = Vec::new();
        let id = case.arg("id.json");
        if !identity.is_empty() {
            case.plant("id.json", identity.as_bytes());
            extra = vec!["--identity", id.as_str()];
        }
        let named = if demangler == "absent-stand-in" {
            case.arg(demangler)
        } else {
            demangler.to_owned()
        };
        let (exit, _, err) = case.scanned(bytes, &named, &extra);
        assert_eq!(exit, 2, "{label}: {err}");
        assert!(
            err.starts_with("scan-barriers: refused: ") && err.contains(reason),
            "{label}: {err}"
        );
        let report = case.document("r.json").expect("the report is written");
        assert!(string(get(&report, "reason")).contains(reason), "{label}");
        assert_eq!(get(&report, "credited"), &Value::Bool(false), "{label}");
        let version = get(get(&report, "demangler"), "version");
        if demangler != "absent-stand-in" {
            assert_eq!(version, &json::parse(r#"["stand-in 1.0"]"#).unwrap());
        }
        assert!(!case.path("e.json").exists(), "{label}");
    }
    let case = Case::new("barrier-identity");
    let planted = format!(r#"{{"sha256": "{digest}", "revision": "r1"}}"#);
    case.plant("id.json", planted.as_bytes());
    let id = case.arg("id.json");
    assert_eq!(
        case.scanned(Some(&image), "copy", &["--identity", &id]).0,
        0
    );
    let report = case.document("r.json").expect("the report is written");
    let sorted = json::text_sorted(&json::parse(&planted).unwrap());
    assert_eq!(json::text_sorted(get(&report, "identity")), sorted);
    let case = Case::new("barrier-suffix");
    case.stand_in("suffix", "sed 's/$/ (.llvm.7)/'\n");
    assert_eq!(case.scanned(Some(&image), "suffix", &[]).0, 0);
}

#[test]
fn output_that_is_no_utf_8_and_an_identity_nested_too_deep_end_the_scan_with_no_report() {
    let image = credited_image();
    let case = Case::new("barrier-bytes-version");
    let version =
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '\\377'; exit 0; fi\nexec cat\n";
    script(&case.path("bytes"), version);
    let (exit, _, err) = case.scanned(Some(&image), "bytes", &[]);
    assert_eq!(exit, 2);
    assert!(
        err.starts_with("scan-barriers: refused: the version's standard output is no UTF-8: "),
        "{err}"
    );
    assert!(!case.path("r.json").exists() && !case.path("e.json").exists());
    let case = Case::new("barrier-bytes-names");
    case.stand_in("bytes", "cat >/dev/null\nprintf '\\377\\n'\n");
    let (exit, _, err) = case.scanned(Some(&image), "bytes", &[]);
    assert_eq!(exit, 2);
    assert!(
        err.starts_with("scan-barriers: refused: the demangler's standard output is no UTF-8: "),
        "{err}"
    );
    assert!(!case.path("r.json").exists() && !case.path("e.json").exists());
    let case = Case::new("barrier-deep");
    let levels = json::MAX_DEPTH + 1;
    let deep = format!("{}{}", "[".repeat(levels), "]".repeat(levels));
    case.plant("id.json", deep.as_bytes());
    let id = case.arg("id.json");
    let (exit, _, err) = case.scanned(Some(&image), "copy", &["--identity", &id]);
    assert_eq!((exit, err.lines().count()), (1, 1), "{err}");
    assert!(
        err.starts_with("scan-barriers: the identity file "),
        "{err}"
    );
    assert!(!case.path("r.json").exists() && !case.path("e.json").exists());
    case.plant("shallow.json", b"[[]]");
    let id = case.arg("shallow.json");
    let args = case.scan_args(None, "copy", &["--identity", &id]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    assert_eq!(case.run(&args).0, 0);
}

#[test]
fn a_failed_write_of_either_stream_exits_120() {
    let case = Case::new("barrier-streams");
    let scan = case.scan_args(Some(&credited_image()), "copy", &[]);
    let scan: Vec<&str> = scan.iter().map(String::as_str).collect();
    let absent = case.arg("absent.json");
    let (x, r, d) = (case.arg("x"), case.arg("fault.json"), case.arg("decl.json"));
    let fault = [
        "scan",
        "--executable",
        &x,
        "--output",
        &r,
        "--declaration",
        &d,
        "--demangler",
        " ",
    ];
    let rows: [(&[&str], bool, u8); 6] = [
        (&["limits"], true, 0),
        (&["-h"], true, 0),
        (&["scan"], false, 2),
        (&["select", "--cargo-json", &absent], false, 2),
        (&fault, false, 1),
        (&scan, false, 0),
    ];
    let environ = case.environ(&[]);
    for (args, out_fails, exit) in rows {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let ended = if out_fails {
            case.streams(&environ, args, &mut Failing, &mut err)
        } else {
            case.streams(&environ, args, &mut out, &mut Failing)
        };
        assert_eq!(ended, 120, "{args:?}");
        if out_fails {
            let line = "scan-barriers: standard output: File too large (os error 27)\n";
            assert_eq!(String::from_utf8_lossy(&err), line, "{args:?}");
        }
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let ended = case.streams(&environ, args, &mut out, &mut err);
        assert_eq!(ended, exit, "{args:?}: {}", String::from_utf8_lossy(&err));
        assert_ne!(out.len() + err.len(), 0, "{args:?}");
    }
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
        let (x, o, e, d) = (
            case.arg("x"),
            case.arg(output),
            case.arg(extents),
            case.arg("decl.json"),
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
            "copy",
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
    let unread = format!(
        "unreadable {missing}: [Errno 2] No such file or directory: {}",
        Text::from(missing.as_str()).repr()
    );
    assert_eq!(
        (exit, string(get(&document, "unread"))),
        (1, unread.as_str())
    );
    for name in ["dir.json", "bytes.json", "brace.json"] {
        let (exit, document) = judged(&case, name);
        assert_eq!(exit, 1, "{name}");
        assert!(
            string(get(&document, "unread")).starts_with("unreadable "),
            "{name}"
        );
    }
    for (name, class, key) in [
        ("x86.json", "ValueError", "sentence"),
        ("list.json", "AttributeError", "statement"),
        ("word.json", "ValueError", "statement"),
    ] {
        let (exit, document) = judged(&case, name);
        let malformed = get(&document, "malformed");
        assert_eq!(
            (exit, string(get(malformed, "class"))),
            (1, class),
            "{name}"
        );
        get(malformed, key);
    }
    let (exit, document) = judged(&case, "refused.json");
    assert_eq!(exit, 0);
    assert_eq!(get(&document, "credited"), &Value::Bool(false));
    assert_eq!(string(get(&document, "sha256")), digest);
    assert_eq!(string(get(&document, "machine")), "aarch64");
    assert_eq!(verdicts(&document), ["refused", "refused"]);
    for (levels, exit) in [(897, 0), (898, 1)] {
        let nested = format!("{}{}", "[".repeat(levels), "]".repeat(levels));
        let name = format!("deep-{levels}.json");
        case.plant(
            &name,
            record(&format!(
                r#"{{"refused": "zero size", "unused \"[": {nested}}}"#
            ))
            .as_bytes(),
        );
        let (ended, document) = judged(&case, &name);
        assert_eq!(ended, exit, "{levels}");
        if exit == 1 {
            assert!(
                string(get(&document, "unread"))
                    .ends_with(": the record nests deeper than 900 levels"),
                "{document:?}"
            );
        }
    }
    fs::write(
        case.path("verification/barriers/expected.json"),
        br#"{"sites": []}"#,
    )
    .unwrap();
    let (exit, document) = judged(&case, "refused.json");
    assert_eq!(exit, 2);
    assert!(string(get(&document, "refused")).starts_with("the declaration needs sites"));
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

#[test]
fn a_failed_close_behind_a_whole_read_returns_the_close_error() {
    let case = Case::new("barrier-close");
    let path = case.plant("bytes", b"whole");
    assert_eq!(
        read_pure(path.as_os_str(), fixtures::close),
        Ok(b"whole".to_vec())
    );
    let failing = |file| {
        fixtures::close(file)?;
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let statement = read_pure(path.as_os_str(), failing).expect_err("the close error is returned");
    assert!(
        statement.starts_with(&Text::from("[Errno 5] ")),
        "{statement:?}"
    );
}

#[test]
fn select_prints_the_bytes_of_a_path_that_is_no_utf_8() {
    let case = Case::new("barrier-bytes-path");
    let mut name = case.0.0.clone().into_os_string().into_vec();
    name.extend_from_slice(b"/kestrike-\xff");
    let executable = PathBuf::from(OsStr::from_bytes(&name));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&executable)
        .expect("the executable is new");
    let (quoted, message) = artifact(&executable);
    assert!(quoted.ends_with("\\udcff\""), "{quoted}");
    case.plant("build.json", format!("{message}\n").as_bytes());
    let build = case.arg("build.json");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let args = ["select", "--cargo-json", build.as_str()];
    let exit = case.streams(&case.environ(&[]), &args, &mut out, &mut err);
    name.push(b'\n');
    assert_eq!((exit, out, err), (0, name, Vec::new()));
}

#[test]
fn a_selected_executable_that_is_gone_is_refused_as_no_regular_file() {
    let case = Case::new("barrier-gone");
    let executable = case.0.0.join("kestrike-gone");
    let (_, message) = artifact(&executable);
    case.plant("build.json", format!("{message}\n").as_bytes());
    let build = case.arg("build.json");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let args = ["select", "--cargo-json", build.as_str()];
    let exit = case.streams(&case.environ(&[]), &args, &mut out, &mut err);
    let refused = format!(
        "scan-barriers: refused: the build's library-test executable {} is no regular file on this host\n",
        python::repr_3_9(&Value::String(Text::from_os(executable.as_os_str())))
    );
    assert_eq!(
        (exit, out, String::from_utf8(err).expect("the line is text")),
        (2, Vec::new(), refused)
    );
}

/// `identity` records the selected executable's path and SHA-256 digest alongside the CI run ID,
/// attempt, and job. `revision` records the checkout's `HEAD` commit. `identity` refuses the build if
/// `CARGO_PROFILE_DEV_LTO` is unset, `--target-features` is empty, or the pins contain invalid
/// UTF-8. These failures leave the output uncreated. `identity` rejects output paths that traverse
/// or end at a symlink and leaves the symlink target unchanged.
#[test]
fn identity_writes_the_selected_build_under_the_lane_s_variables() {
    let case = Case::new("barrier \"identity\"");
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&case.0.0)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", &case.0.0)
            .stdin(std::process::Stdio::null())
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
    let (quoted, message) = artifact(&executable);
    let mut build = b"\xffnot json\n".to_vec();
    build.extend_from_slice(format!("{message}\n").as_bytes());
    case.plant("build.json", &build);
    case.plant("pins.txt", b"- rustc 1.99.0\n");
    case.plant("bytes.txt", b"- rustc \xff\n");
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
    let (exit, _, err) = case.run_in(&case.environ(&lane[1..]), &args);
    assert_eq!(
        (exit, err.as_str()),
        (
            2,
            "scan-barriers: refused: the build pins no LTO setting: CARGO_PROFILE_DEV_LTO is unset\n"
        )
    );
    let mut empty = args;
    empty[4] = "";
    let (exit, _, err) = case.run_in(&case.environ(&lane), &empty);
    assert_eq!(
        (exit, err.as_str()),
        (
            2,
            "scan-barriers: refused: the compiler reported no target features\n"
        )
    );
    let bytes = case.arg("bytes.txt");
    let mut pinned = args;
    pinned[6] = &bytes;
    let (exit, _, err) = case.run_in(&case.environ(&lane), &pinned);
    assert_eq!(exit, 2);
    assert!(
        err.starts_with("scan-barriers: refused: the file is no UTF-8: "),
        "{err}"
    );
    assert!(!case.path("identity.json").exists());
    assert_eq!(
        case.run_in(&case.environ(&lane), &args),
        (0, String::new(), String::new())
    );
    let written = fs::read_to_string(case.path("identity.json")).unwrap();
    let expected = format!(
        "{{\n  \"revision\": \"{revision}\",\n  \"ci\": {{\n    \"GITHUB_RUN_ID\": \"7\",\n    \"GITHUB_RUN_ATTEMPT\": \"1\",\n    \"GITHUB_JOB\": \"barriers\"\n  }},\n  \"executable\": {quoted},\n  \"sha256\": \"{}\",\n  \"profile\": \"test\",\n  \"cargo_profile\": {{\n    \"test\": true\n  }},\n  \"lto\": \"false\",\n  \"profile_env\": {{\n    \"CARGO_PROFILE_DEV_LTO\": \"false\"\n  }},\n  \"rustflags\": null,\n  \"target_features\": [\n    \"neon\",\n    \"lse\"\n  ],\n  \"native_build\": [\n    \"- rustc 1.99.0\"\n  ]\n}}\n",
        python::hexdigest(b"")
    );
    assert_eq!(written, expected);
    case.plant("target", b"kept\n");
    DirBuilder::new()
        .mode(0o700)
        .create(case.path("real"))
        .expect("the linked directory's referent is made");
    symlink(case.path("real"), case.path("linked")).expect("the directory link is new");
    symlink(case.path("target"), case.path("target-link")).expect("the file link is new");
    for output in ["target-link", "linked/identity.json"] {
        let output = case.arg(output);
        let mut linked = args;
        linked[8] = &output;
        let (exit, _, err) = case.run_in(&case.environ(&lane), &linked);
        assert_eq!(exit, 2, "{output}: {err}");
        let sentence = if output.ends_with("target-link") {
            "names an existing entry that is not a regular file"
        } else {
            "a symbolic link"
        };
        assert!(
            err.starts_with("scan-barriers: refused: ") && err.contains(sentence),
            "{output}: {err}"
        );
        assert_eq!(fs::read(case.path("target")).unwrap(), b"kept\n");
        assert!(
            fs::symlink_metadata(case.path("target-link"))
                .unwrap()
                .is_symlink()
        );
        assert_eq!(fs::read_dir(case.path("real")).unwrap().count(), 0);
    }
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
    let (_, message) = artifact(&executable);
    let mut cargo = b"\xff\r\n".to_vec();
    cargo.extend_from_slice(format!("{message}\r\n").as_bytes());
    case.plant("build.json", &cargo);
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

const SIGCHLD_ROLE: &str = "SCAN_BARRIERS_SIGCHLD_STARTED";

/// A default run is the control arm: the stand-in starts, leaves its marker and prints its version.
/// Under [`the_version_case_refuses_where_its_runner_ignores_sigchld`] the same case runs with SIGCHLD
/// ignored, and `tool_version` returns an `End::Refused` error with the sentence [`SIGCHLD_IGNORED`]
/// before the stand-in starts. The writer child that `script` starts cannot be reaped while SIGCHLD
/// is ignored, so the ignored arm writes the stand-in from this process.
#[test]
fn an_ignored_sigchld_is_refused_before_the_version_query_starts() {
    let ignored = started_again(SIGCHLD_ROLE).is_some();
    assert_eq!(refuse_ignored_sigchld().is_err(), ignored);
    let scratch = Scratch::new("barrier-version-sigchld");
    let stand_in = scratch.0.join("version");
    let text = "#!/bin/sh\n/usr/bin/touch \"$0.started\"\necho 'stand-in 1.0'\n";
    if ignored {
        fs::write(&stand_in, text).expect("the stand-in is written");
        fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o755)).expect("chmod");
    } else {
        script(&stand_in, text);
    }
    let environ: Environ = vec![("PATH".into(), std::env::var_os("PATH").unwrap_or_default())];
    let version = tool_version(&[Text::from_os(stand_in.as_os_str())], &environ);
    let started = scratch.0.join("version.started").exists();
    if ignored {
        assert!(
            matches!(&version, Err(End::Refused(refusal)) if *refusal.sentence() == SIGCHLD_IGNORED),
            "{version:?}"
        );
    } else {
        assert_eq!(version, Ok(Some(vec![Text::from("stand-in 1.0")])));
    }
    assert_eq!(started, !ignored);
}

#[test]
fn the_version_case_refuses_where_its_runner_ignores_sigchld() {
    let start = Start::new(SIGCHLD_ROLE);
    let named = format!("{SIGCHLD_ROLE}={}", start.place().display());
    passes_under(
        module_path!(),
        "an_ignored_sigchld_is_refused_before_the_version_query_starts",
        &["--ignore-signal=CHLD", named.as_str()],
    );
    assert!(start.taken(), "the role claimed its start");
}
