//! The cases hold [`judge`] and [`judge_launch`] to the rows of `judge_recorded.json`, which the
//! lane script gave over the receipts of its own runs. Each case writes the row's manifest and
//! receipts into a scratch directory and uses the registry answer the document records for that
//! manifest.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::{LaunchError, judge, judge_launch};
use crate::hardware_lane::Error;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::python::repr;
use crate::text::Text;

const RECORDED: &str = include_str!("judge_recorded.json");

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(RECORDED) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is an object: {other:?}"),
});

fn member<'v>(object: &'v Object, key: &str) -> &'v Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the document holds {key}"))
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("the document's text is UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
}

fn rows(key: &str) -> Vec<&'static Object> {
    array(member(&DOCUMENT, key)).iter().map(object).collect()
}

fn manifest_text(name: &str) -> &'static str {
    string(member(object(member(&DOCUMENT, "manifests")), name))
}

fn receipt(name: &str) -> &'static Value {
    member(object(member(&DOCUMENT, "receipts")), name)
}

/// The recorded answer of the registry's child for the manifest `name`: `None` where it admits the
/// profiles, else the refusal's sentence.
fn registry_answer(name: &str) -> Option<&'static str> {
    match member(object(member(&DOCUMENT, "registry")), name) {
        Value::Null => None,
        refused => Some(string(refused)),
    }
}

/// `Written` owns one row's scratch directory and the name of the last manifest token it wrote.
struct Written {
    scratch: Scratch,
    manifest: Option<&'static str>,
}

impl Written {
    fn new() -> Self {
        Self {
            scratch: Scratch::new("hardware-lane-judge"),
            manifest: None,
        }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.scratch.0.join(name)
    }

    /// `token` writes a scratch file for `@manifest`, `@manifest-line`, `@receipt` and `@bytes` and
    /// returns its path. For `@absent` it returns the scratch path `absent.json` and writes nothing;
    /// any other token it returns as it stands.
    fn token(&mut self, token: &str) -> OsString {
        let (kind, name) = token.split_once(':').unwrap_or((token, ""));
        let path = match kind {
            "@manifest" | "@manifest-line" => {
                let mut text = manifest_text(name).to_owned();
                if kind == "@manifest-line" {
                    text.push('\n');
                }
                self.manifest = Some(name_of(name));
                let path = self.at(&format!("manifest-{name}-{}.json", text.len()));
                fs::write(&path, text).expect("the manifest is written");
                path
            }
            "@receipt" => {
                let path = self.at(&format!("receipt-{name}.json"));
                fs::write(&path, json::text(receipt(name))).expect("the receipt is written");
                path
            }
            "@bytes" => {
                let path = self.at("receipt-bytes.json");
                fs::write(&path, name).expect("the bytes are written");
                path
            }
            "@absent" => self.at("absent.json"),
            _ => return OsString::from(token),
        };
        path.into_os_string()
    }
}

fn name_of(name: &str) -> &'static str {
    match name {
        "plain" => "plain",
        "killed" => "killed",
        "uncovered" => "uncovered",
        "malformed" => "malformed",
        other => panic!("no manifest {other}"),
    }
}

fn profiles_of(manifest: &str) -> Value {
    let parsed = json::parse(manifest_text(manifest)).expect("the manifest is JSON");
    member(object(&parsed), "profiles").clone()
}

fn answered<'c>(
    manifest: &'static str,
    calls: &'c RefCell<Vec<Value>>,
) -> impl FnOnce(&Value) -> Result<(), Error> + 'c {
    move |profiles| {
        calls.borrow_mut().push(profiles.clone());
        match registry_answer(manifest) {
            None => Ok(()),
            Some(refused) => Err(Error::Refused(Text::from(refused))),
        }
    }
}

fn ran(calls: &RefCell<Vec<Value>>, manifest: &str, name: &str) {
    let calls = calls.borrow();
    assert_eq!(calls.len(), 1, "{name}");
    assert!(
        crate::python::equal(&calls[0], &profiles_of(manifest)),
        "{name}"
    );
}

struct Run {
    code: u8,
    out: String,
    err: String,
}

#[cfg(target_os = "linux")]
fn run_judge(
    args: &[OsString],
    registry: impl FnOnce(&Value) -> Result<(), Error>,
    stderr: &str,
    revisions: &Cell<usize>,
) -> Run {
    use crate::hardware_host::RevisionError;
    let revision = || {
        revisions.set(revisions.get() + 1);
        Err::<String, _>(RevisionError::Exited {
            code: 128,
            stderr: stderr.to_owned(),
        })
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let top = Path::new("/recorded/top");
    let code = judge(args, top, registry, revision, &mut out, &mut err).expect("the writes pass");
    let utf8 = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the stream is UTF-8");
    Run {
        code,
        out: utf8(out),
        err: utf8(err),
    }
}

#[cfg(target_os = "linux")]
#[test]
fn each_judge_row_gives_the_script_s_exit_and_line() {
    for row in rows("judge") {
        let name = string(member(row, "name"));
        let line = string(member(row, "line"));
        let mut written = Written::new();
        let recorded: Vec<&str> = array(member(row, "args")).iter().map(string).collect();
        let args: Vec<OsString> = recorded.iter().map(|token| written.token(token)).collect();
        let manifest = written.manifest.unwrap_or("plain");
        let calls = RefCell::new(Vec::new());
        let revisions = Cell::new(0);
        let stderr = line
            .strip_prefix("rejected input: git rev-parse HEAD exited 128: ")
            .map_or("", str::trim_end);
        let judged = run_judge(&args, answered(manifest, &calls), stderr, &revisions);
        let code = json::text(member(row, "exit"));
        assert_eq!(judged.code.to_string(), code, "{name}");
        let usage = judged.err.starts_with("usage: hardware-lane.py judge [-h]");
        match row.get("differs") {
            None => assert_eq!(
                (judged.out.as_str(), judged.err.as_str()),
                (line, ""),
                "{name}"
            ),
            Some(_) if usage => assert_eq!((judged.out.as_str(), line), ("", ""), "{name}"),
            Some(_) => {
                assert!(judged.out.starts_with("rejected input: "), "{name}");
                assert_eq!(judged.out.lines().count(), 1, "{name}");
            }
        }
        let unread = recorded
            .windows(2)
            .any(|pair| pair == ["--manifest", "@absent"]);
        if usage || unread || manifest == "malformed" {
            assert!(calls.borrow().is_empty(), "{name}");
        } else {
            ran(&calls, manifest, name);
        }
        let given = recorded
            .iter()
            .position(|word| *word == "--revision")
            .is_some_and(|at| !recorded[at + 1].is_empty());
        let read = judged.code < 2 || line.contains("git rev-parse HEAD");
        assert_eq!(revisions.get(), usize::from(read && !given), "{name}");
    }
}

fn launch_row(name: &str) -> &'static Object {
    rows("judge_launch")
        .into_iter()
        .find(|row| string(member(row, "name")) == name)
        .unwrap_or_else(|| panic!("no launch row {name}"))
}

fn row_receipt(row: &'static Object) -> &'static Value {
    match row.get("receipt_of") {
        Some(name) => receipt(string(name)),
        None => member(row, "receipt"),
    }
}

type Launched = Result<Vec<Text>, LaunchError<Error>>;

/// `launch` runs [`judge_launch`] over the row's manifest, receipt and identity, and returns the
/// judgment beside the profiles of each registry check it ran.
fn launch(row: &'static Object) -> (Launched, Vec<Value>) {
    let manifest = row.get("manifest").map_or("plain", string);
    let scratch = Scratch::new("hardware-lane-launch");
    let path = scratch.0.join(format!("{manifest}.json"));
    if manifest != "@absent" {
        fs::write(&path, manifest_text(manifest)).expect("the manifest is written");
    }
    let calls = RefCell::new(Vec::new());
    let registry = answered(name_or_absent(manifest), &calls);
    let judged = judge_launch(&path, row_receipt(row), member(row, "expected"), registry);
    (judged, calls.into_inner())
}

fn name_or_absent(manifest: &str) -> &'static str {
    if manifest == "@absent" {
        "plain"
    } else {
        name_of(manifest)
    }
}

fn texts(value: &Value) -> Vec<Text> {
    array(value)
        .iter()
        .map(|said| Text::from(string(said)))
        .collect()
}

#[test]
fn each_launch_row_gives_the_script_s_reasons_refusal_or_fault() {
    for row in rows("judge_launch") {
        let name = string(member(row, "name"));
        let (judged, calls) = launch(row);
        let manifest = row.get("manifest").map_or("plain", string);
        if ["malformed", "@absent"].contains(&manifest) {
            assert!(calls.is_empty(), "{name}");
        } else {
            assert_eq!(calls.len(), 1, "{name}");
            assert!(
                crate::python::equal(&calls[0], &profiles_of(manifest)),
                "{name}"
            );
        }
        match (
            judged,
            row.get("reasons"),
            row.get("refused"),
            row.get("raised"),
        ) {
            (Ok(reasons), Some(recorded), None, None) => {
                assert_eq!(reasons, texts(recorded), "{name}");
            }
            (
                Err(
                    LaunchError::Manifest(Error::Refused(said))
                    | LaunchError::Registry(Error::Refused(said)),
                ),
                None,
                Some(refused),
                None,
            ) => assert_eq!(said, Text::from(string(refused)), "{name}"),
            (Err(LaunchError::Manifest(Error::System(_))), None, None, Some(raised)) => {
                assert_eq!(string(raised), "FileNotFoundError", "{name}");
            }
            (Err(LaunchError::Fault(_)), None, None, Some(raised)) => {
                let raised = string(raised);
                assert!(
                    ["TypeError", "KeyError", "AttributeError"].contains(&raised),
                    "{name}: {raised}"
                );
            }
            (other, ..) => panic!("{name}: {other:?}"),
        }
    }
}

fn reasons_of(name: &str) -> Vec<String> {
    match launch(launch_row(name)).0 {
        Ok(reasons) => reasons.iter().map(Text::to_string).collect(),
        other => panic!("{name}: {other:?}"),
    }
}

#[test]
fn a_launched_role_credits_only_under_the_identity_its_caller_supplied() {
    let identity = object(member(launch_row("the launched identity"), "expected"));
    assert_eq!(reasons_of("the launched identity"), Vec::<String>::new());
    for name in ["profile", "role", "episode", "revision", "mappings"] {
        let row = format!("another {name}");
        let value = member(object(member(launch_row(&row), "expected")), name);
        let reasons = reasons_of(&row);
        let launched = format!("not the launched {}", repr(value));
        assert!(
            reasons
                .first()
                .is_some_and(|first| first.contains(&launched)),
            "{row}: {reasons:?}"
        );
    }
    assert!(
        reasons_of("no witnesses")
            .join(" ")
            .contains("lacks witnesses"),
        "the launched identity alone earns nothing: the evidence is judged as `judge` judges it"
    );
    let forged = object(member(
        object(row_receipt(launch_row("a case without mappings"))),
        "hardware",
    ));
    let second = member(object(&array(member(forged, "cases"))[1]), "mappings");
    let unmapped = format!(
        "records mappings [None, {}], not the launched",
        repr(second)
    );
    assert!(reasons_of("a case without mappings")[0].contains(&unmapped));
    for name in ["profile", "role", "episode", "revision"] {
        let named = format!(
            "names {name} None, not the launched {}",
            repr(member(identity, name))
        );
        assert!(
            reasons_of(&format!("no {name}"))[0].contains(&named),
            "no {name}"
        );
    }
    match launch(launch_row("a manifest the registry does not cover")).0 {
        Err(LaunchError::Registry(Error::Refused(said))) => {
            assert!(
                said.to_string()
                    .contains("hardware-privileged registry rows differ")
            );
        }
        other => panic!("the registry refuses the manifest: {other:?}"),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Interrupted;

impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the check was interrupted")
    }
}

#[test]
fn each_call_runs_its_check_and_a_check_s_own_error_passes_through() {
    let row = launch_row("the launched identity");
    let scratch = Scratch::new("hardware-lane-check");
    let path = scratch.0.join("plain.json");
    fs::write(&path, manifest_text("plain")).expect("the manifest is written");
    let (receipt, expected) = (row_receipt(row), member(row, "expected"));
    let calls = Cell::new(0);
    for _ in 0..3 {
        let admits = |_: &Value| {
            calls.set(calls.get() + 1);
            Ok::<(), Interrupted>(())
        };
        assert_eq!(
            judge_launch(&path, receipt, expected, admits).map_err(|error| error.to_string()),
            Ok(Vec::new())
        );
    }
    assert_eq!(calls.get(), 3);
    match judge_launch(&path, receipt, expected, |_: &Value| Err(Interrupted)) {
        Err(LaunchError::Registry(Interrupted)) => {}
        other => panic!("the check's error, not {other:?}"),
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_registry_check_runs_before_any_receipt_is_read() {
    let mut written = Written::new();
    let args: Vec<OsString> = ["--profile", "host-pair", "--manifest", "@manifest:plain"]
        .into_iter()
        .chain(["--revision", "f", "@absent"])
        .map(|token| written.token(token))
        .collect();
    let revisions = Cell::new(0);
    let refusing = |_: &Value| Err(Error::Refused(Text::from("the rows differ")));
    let judged = run_judge(&args, refusing, "", &revisions);
    assert_eq!(
        (judged.code, judged.out.as_str()),
        (2, "rejected input: the rows differ\n")
    );
    let judged = run_judge(&args, |_: &Value| Ok(()), "", &revisions);
    assert_eq!(judged.code, 2);
    assert!(
        judged.out.starts_with("rejected input: the receipt "),
        "{}",
        judged.out
    );
    assert_eq!(revisions.get(), 0);
}

struct Refusing;

impl Write for Refusing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_entry_writes_its_help_and_returns_a_failed_write_of_its_line() {
    let revisions = Cell::new(0);
    let help = run_judge(&[OsString::from("-h")], |_: &Value| Ok(()), "", &revisions);
    assert_eq!((help.code, help.err.as_str()), (0, ""));
    assert!(
        help.out
            .starts_with("usage: hardware-lane.py judge [-h] [--manifest MANIFEST]")
    );
    assert!(help.out.ends_with("  --revision REVISION\n"));
    let mut written = Written::new();
    let args: Vec<OsString> = ["--profile", "host-pair", "--manifest", "@manifest:plain"]
        .into_iter()
        .chain(["--revision", "f", "@absent"])
        .map(|token| written.token(token))
        .collect();
    let failed = judge(
        &args,
        Path::new("/recorded/top"),
        |_: &Value| Ok::<(), Error>(()),
        || Ok::<String, Error>(String::new()),
        &mut Refusing,
        &mut Vec::new(),
    );
    assert_eq!(
        failed.map_err(|error| error.kind()),
        Err(io::ErrorKind::BrokenPipe)
    );
    let mut out = Vec::new();
    let passed = judge(
        &args,
        Path::new("/recorded/top"),
        |_: &Value| Ok::<(), Error>(()),
        || Ok::<String, Error>(String::new()),
        &mut out,
        &mut Vec::new(),
    );
    assert_eq!(passed.map_err(|error| error.kind()), Ok(2));
    assert!(out.starts_with(b"rejected input: the receipt "));
}

#[cfg(target_os = "linux")]
#[test]
fn a_receipt_nested_past_the_reader_s_limit_or_marked_utf8_is_rejected_input() {
    let nested = format!(
        "{}{}",
        "[".repeat(json::MAX_DEPTH + 1),
        "]".repeat(json::MAX_DEPTH + 1)
    );
    let owner = json::text(receipt("paired-owner"));
    for (bytes, said) in [
        (nested, "is no JSON document"),
        (format!("\u{feff}{owner}"), "is no JSON document"),
        (format!("{owner}\u{0}"), "is no JSON document"),
    ] {
        let mut written = Written::new();
        let path = written.at("marked.json");
        fs::write(&path, bytes.as_bytes()).expect("the receipt is written");
        let mut args: Vec<OsString> = ["--profile", "host-pair", "--manifest", "@manifest:plain"]
            .into_iter()
            .chain(["--revision", "f"])
            .map(|token| written.token(token))
            .collect();
        args.push(path.into_os_string());
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        assert_eq!(judged.code, 2);
        assert!(
            judged.out.starts_with("rejected input: the receipt "),
            "{}",
            judged.out
        );
        assert!(judged.out.contains(said), "{}", judged.out);
    }
    let mut written = Written::new();
    let path = written.at("latin.json");
    fs::write(&path, b"\xff").expect("the receipt is written");
    let mut args: Vec<OsString> = ["--profile", "host-pair", "--manifest", "@manifest:plain"]
        .into_iter()
        .map(|token| written.token(token))
        .collect();
    args.push(path.into_os_string());
    let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
    assert_eq!(judged.code, 2);
    assert!(
        judged.out.contains("is not UTF-8 from byte 0"),
        "{}",
        judged.out
    );
}
