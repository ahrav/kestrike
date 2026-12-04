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
use crate::args::Kind;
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
    fn token(&mut self, token: &'static str) -> OsString {
        let (kind, name) = token.split_once(':').unwrap_or((token, ""));
        let path = match kind {
            "@manifest" | "@manifest-line" => {
                let mut text = manifest_text(name).to_owned();
                if kind == "@manifest-line" {
                    text.push('\n');
                }
                self.manifest = Some(name);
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

fn run_judge(
    args: &[OsString],
    registry: impl FnOnce(&Value) -> Result<(), Error>,
    stderr: &str,
    revisions: &Cell<usize>,
) -> Run {
    let top = Path::new("/recorded/top");
    run_judge_at(top, args, registry, Err(stderr), revisions)
}

fn run_judge_at(
    top: &Path,
    args: &[OsString],
    registry: impl FnOnce(&Value) -> Result<(), Error>,
    answer: Result<&str, &str>,
    revisions: &Cell<usize>,
) -> Run {
    let revision = || {
        revisions.set(revisions.get() + 1);
        match answer {
            Ok(revision) => Ok(revision.to_owned()),
            Err(stderr) => Err(format!("git rev-parse HEAD exited 128: {stderr}")),
        }
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = judge(top, args, registry, revision, &mut out, &mut err).expect("the writes pass");
    let utf8 = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the stream is UTF-8");
    Run {
        code,
        out: utf8(out),
        err: utf8(err),
    }
}

/// The library's line or usage error for a row that states a difference, with each scratch path
/// written as `/recorded/judged`.
fn differing(name: &str) -> &'static str {
    match name {
        "a manifest path that names no file" => {
            "rejected input: the hardware manifest '/recorded/judged/absent.json' cannot be read: No such file or directory (os error 2)\n"
        }
        "a receipt path that names no file"
        | "a receipt path that names no file with no revision" => {
            "rejected input: the receipt '/recorded/judged/absent.json' cannot be read: No such file or directory (os error 2)\n"
        }
        "a receipt that is no JSON" => {
            "rejected input: the receipt '/recorded/judged/receipt-bytes.json' is no JSON document: expected a key at byte 1\n"
        }
        "a receipt behind -- that opens with a dash" => {
            "rejected input: the receipt '--x' cannot be read: No such file or directory (os error 2)\n"
        }
        "a receipt of null" => {
            "rejected input: a receipt: null stands where an object is read by key\n"
        }
        "no profile" => "the following arguments are required: --profile",
        "a receipt behind a later option"
        | "a receipt ahead of the options and one behind them" => {
            "unrecognized arguments: /recorded/judged/receipt-paired-client.json"
        }
        "an unknown option" => "unrecognized arguments: --bogus",
        other => panic!("no library sentence for {other}"),
    }
}

/// `isolated` runs `call` on a thread whose working directory is a fresh empty scratch directory,
/// from which a relative receipt path resolves.
#[cfg(target_os = "linux")]
fn isolated(call: impl FnOnce() + Send) {
    let empty = Scratch::new("hardware-lane-judge-cwd");
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds
                // its own working directory.
                let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
                assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
                std::env::set_current_dir(&empty.0).expect("the thread enters its directory");
                call();
            })
            .join()
            .expect("the thread's call returns");
    });
}

#[cfg(not(target_os = "linux"))]
fn isolated(call: impl FnOnce() + Send) {
    call();
}

#[test]
fn each_judge_row_gives_the_script_s_exit_and_line() {
    isolated(each_judge_row);
}

fn each_judge_row() {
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
        let scratch = written
            .scratch
            .0
            .to_str()
            .expect("the scratch path is UTF-8");
        let placed = |stream: &str| stream.replace(scratch, "/recorded/judged");
        match row.get("differs") {
            None => assert_eq!(
                (judged.out.as_str(), judged.err.as_str()),
                (line, ""),
                "{name}"
            ),
            Some(_) if usage => {
                assert_eq!((judged.out.as_str(), line), ("", ""), "{name}");
                let refusal = format!(
                    "{}\nhardware-lane.py judge: error: {}\n",
                    super::USAGE,
                    differing(name)
                );
                assert_eq!(placed(&judged.err), refusal, "{name}");
            }
            Some(_) => {
                assert_eq!(
                    (placed(&judged.out).as_str(), judged.err.as_str()),
                    (differing(name), ""),
                    "{name}"
                );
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
    let registry = answered(manifest, &calls);
    let judged = judge_launch(&path, row_receipt(row), member(row, "expected"), registry);
    (judged, calls.into_inner())
}

fn fault_of(name: &str) -> &'static str {
    match name {
        "a receipt that is null" => "a receipt: null stands where an object is read by key",
        "a receipt that is an array" => "a receipt: an array stands where an object is read by key",
        "a receipt that is a string" => "a receipt: a string stands where an object is read by key",
        "a receipt whose hardware is an array" => {
            "a receipt's `hardware`: an array stands where an object is read by key"
        }
        "cases of zero" | "cases of five" => {
            "the receipt's `cases`: an integer stands where items are read"
        }
        "cases of false" => "the receipt's `cases`: a boolean stands where items are read",
        "cases of a string" | "cases of an object" => {
            "a recorded case: a string stands where an object is read by key"
        }
        "an expected of null" => {
            "the launched identity: null stands where an object is read by key"
        }
        "an expected that is an array" => {
            "the launched identity: an array stands where an object is read by key"
        }
        "an expected without mappings" => "the launched identity holds no `mappings`",
        "an expected without profile" => "the launched identity holds no `profile`",
        "an expected profile that is an array" => {
            "the launched `profile`: an array stands where a key or a set member is read"
        }
        "an expected profile that is an object" => {
            "the launched `profile`: an object stands where a key or a set member is read"
        }
        other => panic!("no fault for {other}"),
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
            (Err(LaunchError::Fault(fault)), None, None, Some(raised)) => {
                assert!(
                    ["TypeError", "KeyError", "AttributeError"].contains(&string(raised)),
                    "{name}"
                );
                assert_eq!(fault, Text::from(fault_of(name)), "{name}");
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

#[test]
fn the_registry_check_runs_before_any_receipt_is_read() {
    let mut written = Written::new();
    let head = ["--profile", "host-pair", "--manifest", "@manifest:plain"];
    let args = |written: &mut Written, last: &'static str| -> Vec<OsString> {
        let words = head.into_iter().chain(["@receipt:paired-owner", last]);
        words.map(|token| written.token(token)).collect()
    };
    let (absent, present) = (
        args(&mut written, "@absent"),
        args(&mut written, "@receipt:paired-client"),
    );
    let paired = string(member(
        object(member(object(receipt("paired-owner")), "hardware")),
        "revision",
    ));
    let revisions = Cell::new(0);
    let refusing = || |_: &Value| Err(Error::Refused(Text::from("the rows differ")));
    let top = Path::new("/recorded/top");
    for args in [&absent, &present] {
        let judged = run_judge_at(top, args, refusing(), Ok(paired), &revisions);
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (2, "rejected input: the rows differ\n", "")
        );
    }
    let failing = |_: &Value| {
        Err(Error::System(io::Error::other(
            "the registry's child stops",
        )))
    };
    let judged = run_judge_at(top, &absent, failing, Ok(paired), &revisions);
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (2, "rejected input: the registry's child stops\n", "")
    );
    let judged = run_judge_at(top, &absent, |_: &Value| Ok(()), Ok(paired), &revisions);
    assert_eq!((judged.code, judged.err.as_str()), (2, ""));
    assert!(
        judged.out.starts_with("rejected input: the receipt "),
        "{}",
        judged.out
    );
    assert_eq!(revisions.get(), 0);
    let (owner, client) = (
        written.at("late-owner.json"),
        written.at("late-client.json"),
    );
    let mut late: Vec<OsString> = head.into_iter().map(|token| written.token(token)).collect();
    late.extend([
        owner.clone().into_os_string(),
        client.clone().into_os_string(),
    ]);
    let writes = |_: &Value| {
        fs::write(&owner, json::text(receipt("paired-owner"))).expect("the receipt is written");
        fs::write(&client, json::text(receipt("paired-client"))).expect("the receipt is written");
        Ok(())
    };
    let judged = run_judge_at(top, &late, writes, Ok(paired), &revisions);
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (
            0,
            "host-pair: credited on platform row x86_64-nitro-ebs\n",
            ""
        )
    );
    assert_eq!(revisions.get(), 1);
}

/// With an unknown profile and an absent receipt, the receipt's read fails first, with no revision
/// read.
#[test]
fn the_receipts_are_read_before_the_profile_is_looked_up() {
    let mut written = Written::new();
    let words = [
        "--profile",
        "no-such-profile",
        "--manifest",
        "@manifest:plain",
    ];
    let words = words
        .into_iter()
        .chain(["@receipt:paired-owner", "@absent"]);
    let args: Vec<OsString> = words.map(|token| written.token(token)).collect();
    let revisions = Cell::new(0);
    let top = Path::new("/recorded/top");
    let judged = run_judge_at(top, &args, |_: &Value| Ok(()), Ok("f"), &revisions);
    let absent = written.at("absent.json");
    let line = format!(
        "rejected input: the receipt '{}' cannot be read: No such file or directory (os error 2)\n",
        absent.display()
    );
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (2, line.as_str(), "")
    );
    assert_eq!(revisions.get(), 0);
}

/// The judge uses the reader's revision when `--revision` is absent or empty: the paired profile's
/// own revision credits, and another revision gives the script's line for the same explicit
/// revision.
#[test]
fn the_reader_s_revision_judges_the_receipts_without_a_given_revision() {
    let paired = string(member(
        object(member(object(receipt("paired-owner")), "hardware")),
        "revision",
    ));
    let other = "f".repeat(40);
    for (row, revision) in [
        ("host-pair: the credited set", paired),
        ("host-pair: another revision", other.as_str()),
    ] {
        let row = rows("judge")
            .into_iter()
            .find(|recorded| string(member(recorded, "name")) == row)
            .expect("the document holds the row");
        let recorded: Vec<&str> = array(member(row, "args")).iter().map(string).collect();
        let at = recorded
            .iter()
            .position(|word| *word == "--revision")
            .expect("a revision");
        for given in [None, Some("")] {
            let mut words = recorded.clone();
            match given {
                None => drop(words.drain(at..at + 2)),
                Some(empty) => words[at + 1] = empty,
            }
            let mut written = Written::new();
            let args: Vec<OsString> = words.iter().map(|token| written.token(token)).collect();
            let revisions = Cell::new(0);
            let top = Path::new("/recorded/top");
            let judged = run_judge_at(top, &args, |_: &Value| Ok(()), Ok(revision), &revisions);
            let code = json::text(member(row, "exit"));
            assert_eq!(judged.code.to_string(), code, "{given:?}");
            assert_eq!(
                (judged.out.as_str(), judged.err.as_str()),
                (string(member(row, "line")), ""),
                "{given:?}"
            );
            assert_eq!(revisions.get(), 1);
        }
    }
}

/// With `--manifest` omitted, the entry reads `scripts/hardware-profiles.json` under `top`. If the
/// file is missing, the entry reports its path in the read error.
#[test]
fn the_manifest_defaults_to_the_profiles_file_under_the_top() {
    let mut written = Written::new();
    let paired = string(member(
        object(member(object(receipt("paired-owner")), "hardware")),
        "revision",
    ));
    let words = ["--profile", "host-pair", "--revision", paired];
    let words = words
        .into_iter()
        .chain(["@receipt:paired-owner", "@receipt:paired-client"]);
    let args: Vec<OsString> = words.map(|token| written.token(token)).collect();
    let top = written.at("top");
    fs::create_dir(&top).expect("the top is made");
    let judged = run_judge_at(&top, &args, |_: &Value| Ok(()), Err(""), &Cell::new(0));
    assert_eq!((judged.code, judged.err.as_str()), (2, ""));
    assert!(
        judged
            .out
            .starts_with("rejected input: the hardware manifest '"),
        "{}",
        judged.out
    );
    assert!(
        judged
            .out
            .contains("/top/scripts/hardware-profiles.json' cannot be read: ")
    );
    fs::create_dir(top.join("scripts")).expect("the scripts directory is made");
    fs::write(
        top.join("scripts/hardware-profiles.json"),
        manifest_text("plain"),
    )
    .expect("the manifest is written");
    let judged = run_judge_at(&top, &args, |_: &Value| Ok(()), Err(""), &Cell::new(0));
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (
            0,
            "host-pair: credited on platform row x86_64-nitro-ebs\n",
            ""
        )
    );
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
        Path::new("/recorded/top"),
        &args,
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
        Path::new("/recorded/top"),
        &args,
        |_: &Value| Ok::<(), Error>(()),
        || Ok::<String, Error>(String::new()),
        &mut out,
        &mut Vec::new(),
    );
    assert_eq!(passed.map_err(|error| error.kind()), Ok(2));
    assert!(out.starts_with(b"rejected input: the receipt "));
}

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

fn judge_row(name: &str) -> &'static Object {
    rows("judge")
        .into_iter()
        .find(|row| string(member(row, "name")) == name)
        .unwrap_or_else(|| panic!("no judge row {name}"))
}

fn paired_revision() -> &'static str {
    string(member(
        object(member(object(receipt("paired-owner")), "hardware")),
        "revision",
    ))
}

/// `--revision=--` compares the literal `--` with the paired receipts' revision and skips reading
/// the checkout's revision.
#[test]
fn an_attached_double_dash_is_the_option_s_value() {
    let row = judge_row("host-pair: another revision");
    let line = string(member(row, "line")).replace(&"f".repeat(40), "--");
    let mut written = Written::new();
    let words = [
        "--profile",
        "host-pair",
        "--manifest",
        "@manifest:plain",
        "--revision=--",
    ];
    let words = words
        .into_iter()
        .chain(["@receipt:paired-owner", "@receipt:paired-client"]);
    let args: Vec<OsString> = words.map(|token| written.token(token)).collect();
    let revisions = Cell::new(0);
    let top = Path::new("/recorded/top");
    let judged = run_judge_at(top, &args, |_: &Value| Ok(()), Ok("f"), &revisions);
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (1, line.as_str(), "")
    );
    assert_eq!(revisions.get(), 0);
}

/// `--manifest=--` fails to read the relative path `--` in the empty working directory, and
/// `--profile=--` finds no profile `--`; each gives exit 2 with no revision read.
#[test]
fn an_attached_double_dash_names_the_manifest_or_the_profile() {
    isolated(|| {
        let receipts = ["@receipt:paired-owner", "@receipt:paired-client"];
        let cases = [
            (
                ["--profile", "host-pair", "--manifest=--"],
                "rejected input: the hardware manifest '--' cannot be read: No such file or directory (os error 2)\n",
            ),
            (
                ["--profile=--", "--manifest", "@manifest:plain"],
                "rejected input: KeyError: '--'\n",
            ),
        ];
        for (words, line) in cases {
            let mut written = Written::new();
            let words = words.into_iter().chain(receipts);
            let args: Vec<OsString> = words.map(|token| written.token(token)).collect();
            let revisions = Cell::new(0);
            let top = Path::new("/recorded/top");
            let judged = run_judge_at(top, &args, |_: &Value| Ok(()), Ok("f"), &revisions);
            assert_eq!(
                (judged.code, judged.out.as_str(), judged.err.as_str()),
                (2, line, "")
            );
            assert_eq!(revisions.get(), 0);
        }
    });
}

/// After options close the receipt run, the parser reports a trailing `--` as unrecognized, along
/// with each following argument, before checking the manifest or reading the revision. The recorded
/// arguments with an empty tail earn credit.
#[test]
fn a_double_dash_behind_a_closed_run_is_unrecognized() {
    let recorded: Vec<&str> = array(member(judge_row("receipts ahead of the options"), "args"))
        .iter()
        .map(string)
        .collect();
    let late = ["--", "@receipt:paired-client"];
    for (tail, words) in [(&[][..], ""), (&late[..1], "--"), (&late[..], "-- ")] {
        let mut written = Written::new();
        let mut args: Vec<OsString> = recorded.iter().map(|token| written.token(token)).collect();
        args.extend(tail.iter().map(|token| written.token(token)));
        let (calls, revisions) = (RefCell::new(Vec::new()), Cell::new(0));
        let judged = run_judge(&args, answered("plain", &calls), "", &revisions);
        if tail.is_empty() {
            let credited = "host-pair: credited on platform row x86_64-nitro-ebs\n";
            assert_eq!((judged.code, judged.out.as_str()), (0, credited));
            continue;
        }
        let client = written.at("receipt-paired-client.json");
        let listed = if tail.len() == 2 {
            format!("{words}{}", client.display())
        } else {
            words.to_owned()
        };
        let refusal = format!(
            "{}\nhardware-lane.py judge: error: unrecognized arguments: {listed}\n",
            super::USAGE
        );
        assert_eq!(
            (judged.code, judged.out.as_str(), judged.err.as_str()),
            (2, "", refusal.as_str())
        );
        assert!(calls.borrow().is_empty());
        assert_eq!(revisions.get(), 0);
    }
}

/// With attached option values, the receipt run starts at the argument following
/// `--revision=<revision>`, and the judge credits the paired receipts.
#[test]
fn attached_option_values_leave_the_receipts_to_the_run() {
    let mut written = Written::new();
    let mut manifest = OsString::from("--manifest=");
    manifest.push(written.token("@manifest:plain"));
    let mut args = vec![OsString::from("--profile=host-pair"), manifest];
    args.push(OsString::from(format!("--revision={}", paired_revision())));
    args.push(written.token("@receipt:paired-owner"));
    args.push(written.token("@receipt:paired-client"));
    let revisions = Cell::new(0);
    let judged = run_judge(&args, |_: &Value| Ok(()), "", &revisions);
    assert_eq!(
        (judged.code, judged.out.as_str(), judged.err.as_str()),
        (
            0,
            "host-pair: credited on platform row x86_64-nitro-ebs\n",
            ""
        )
    );
    assert_eq!(revisions.get(), 0);
}

#[test]
fn each_option_of_the_entry_takes_one_value() {
    for option in &super::OPTIONS {
        assert!(
            matches!(
                option.kind,
                Kind::Help | Kind::Value { .. } | Kind::Repeated { .. } | Kind::Positional
            ),
            "{:?}",
            option.names
        );
    }
}

fn written_receipt(written: &Written, name: &str, text: &str) -> OsString {
    let path = written.at(name);
    fs::write(&path, text).expect("the receipt is written");
    path.into_os_string()
}

fn credited_args(written: &mut Written, owner: OsString) -> Vec<OsString> {
    let words = [
        "--profile",
        "host-pair",
        "--manifest",
        "@manifest:plain",
        "--revision",
    ];
    let mut args: Vec<OsString> = words
        .into_iter()
        .map(|token| written.token(token))
        .collect();
    args.extend([OsString::from(paired_revision()), owner]);
    args.push(written.token("@receipt:paired-client"));
    args
}

/// The judge credits the pair when an unused field brings the owner receipt's depth to
/// `json::MAX_DEPTH`; at `json::MAX_DEPTH + 1`, the judge rejects the input.
#[test]
fn a_receipt_nested_to_the_reader_s_limit_is_judged() {
    let owner = json::text(receipt("paired-owner"));
    let inner = owner.strip_prefix('{').expect("the receipt is an object");
    for (depth, code) in [(json::MAX_DEPTH, 0), (json::MAX_DEPTH + 1, 2)] {
        let arrays = depth - 1;
        let text = format!(
            "{{\"deep\":{}{},{inner}",
            "[".repeat(arrays),
            "]".repeat(arrays)
        );
        let mut written = Written::new();
        let path = written_receipt(&written, "deep.json", &text);
        let args = credited_args(&mut written, path);
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        assert_eq!((judged.code, judged.err.as_str()), (code, ""), "{depth}");
        let line = match code {
            0 => "host-pair: credited on platform row x86_64-nitro-ebs\n",
            _ => "rejected input: the receipt '",
        };
        assert!(judged.out.starts_with(line), "{depth}: {}", judged.out);
    }
}

/// When the owner's `first_failure` puts a lone surrogate in the judgment line, the judge rejects
/// the input and exits with code 2. For `x`, the judge reports `role owner uncredited: x` and exits
/// with code 1.
#[test]
fn a_line_that_holds_a_lone_surrogate_is_rejected_input() {
    let surrogate = Text::from_code_points([0xd800]).expect("a code point");
    for (failure, code, said) in [
        (
            surrogate,
            2,
            "rejected input: the judgment's line holds a lone surrogate\n",
        ),
        (Text::from("x"), 1, "role owner uncredited: x"),
    ] {
        let mut owner = receipt("paired-owner").clone();
        let Value::Object(top) = &mut owner else {
            panic!("the receipt is an object");
        };
        let Some(Value::Object(section)) = top.get_mut("hardware") else {
            panic!("the receipt holds its section");
        };
        section.insert("first_failure", Value::String(failure));
        let mut written = Written::new();
        let path = written_receipt(&written, "failed.json", &json::text(&owner));
        let args = credited_args(&mut written, path);
        let judged = run_judge(&args, |_: &Value| Ok(()), "", &Cell::new(0));
        assert_eq!((judged.code, judged.err.as_str()), (code, ""));
        assert!(judged.out.contains(said), "{}", judged.out);
    }
}

const MAPPINGS: &str = "{'address': None, 'format': '4', 'functions': ['0000:00:00.0'], 'path': '/recorded/stopped/mappings', 'sha256': '7aa901e0e96aee4abd46330e72876b1f6121d84de5b9d323a619d3025e11194c', 'volume': None}";

fn stopped_with(key: &str, value: Value) -> Value {
    let mut forged = receipt("stopped-owner").clone();
    let Value::Object(top) = &mut forged else {
        panic!("the receipt is an object");
    };
    let Some(Value::Object(section)) = top.get_mut("hardware") else {
        panic!("the receipt holds its section");
    };
    section.insert(key, value);
    forged
}

fn identity_with(key: &str, value: Value) -> Value {
    let mut identity = object(member(launch_row("the launched identity"), "expected")).clone();
    identity.insert(key, value);
    Value::Object(identity)
}

fn parsed(text: &str) -> Value {
    json::parse(text).expect("the value is JSON")
}

fn launched_over(receipt: &Value, expected: &Value) -> Result<Vec<String>, String> {
    let scratch = Scratch::new("hardware-lane-launched");
    let path = scratch.0.join("plain.json");
    fs::write(&path, manifest_text("plain")).expect("the manifest is written");
    let admits = |_: &Value| Ok::<(), Error>(());
    match judge_launch(&path, receipt, expected, admits) {
        Ok(reasons) => Ok(reasons.iter().map(Text::to_string).collect()),
        Err(error) => Err(error.to_string()),
    }
}

/// The identity names a profile the manifest lacks: the reasons list the receipt's mismatches first
/// and the undeclared profile last, and `cases` of 5 is a fault.
#[test]
fn launch_reasons_under_an_undeclared_profile_are_the_script_s() {
    let undeclared = identity_with("profile", parsed("\"no-such-profile\""));
    let named = "the receipt names profile 'spdk-volume-stop', not the launched 'no-such-profile'";
    let lacks = "the manifest declares no profile 'no-such-profile'";
    let empty = format!("the receipt records mappings [], not the launched {MAPPINGS}");
    let unmapped =
        format!("the receipt records mappings [None, None], not the launched {MAPPINGS}");
    for (cases, mapped) in [
        ("0", &empty),
        ("false", &empty),
        ("null", &empty),
        ("\"ab\"", &unmapped),
    ] {
        let receipt = stopped_with("cases", parsed(cases));
        let reasons = vec![named.to_owned(), mapped.clone(), lacks.to_owned()];
        assert_eq!(launched_over(&receipt, &undeclared), Ok(reasons), "{cases}");
    }
    let receipt = stopped_with("cases", parsed("5"));
    let fault = "the receipt's `cases`: an integer stands where items are read";
    assert_eq!(launched_over(&receipt, &undeclared), Err(fault.to_owned()));
    let unnamed = [
        "the receipt names profile None, not the launched 'no-such-profile'",
        "the receipt names role None, not the launched 'owner'",
        "the receipt names episode None, not the launched 'local-411986-1796364929429003191'",
        "the receipt names revision None, not the launched 'e93c57af7cd082aa70f1589e95668d214d488a9d'",
    ];
    let mut reasons: Vec<String> = unnamed.into_iter().map(str::to_owned).collect();
    reasons.extend([empty, lacks.to_owned()]);
    assert_eq!(launched_over(&Value::Null, &undeclared), Ok(reasons));
}

/// The receipt's first case holds the launched mappings and its second case another digest, which
/// makes `judge_launch` report the mappings mismatch and withhold credit from role `owner` because
/// its cases disagree on `mappings`.
#[test]
fn a_later_case_with_other_mappings_earns_no_launch_credit() {
    let mut later = receipt("stopped-owner").clone();
    let cases = match &mut later {
        Value::Object(top) => top.get_mut("hardware"),
        _ => None,
    };
    let Some(Value::Object(section)) = cases else {
        panic!("the receipt holds its section");
    };
    let Some(Value::Array(cases)) = section.get_mut("cases") else {
        panic!("the section holds its cases");
    };
    let Value::Object(second) = &mut cases[1] else {
        panic!("the second case is an object");
    };
    let Some(Value::Object(mappings)) = second.get_mut("mappings") else {
        panic!("the second case holds its mappings");
    };
    mappings.insert("sha256", Value::String(Text::from("1".repeat(64))));
    let other = MAPPINGS.replace(
        "7aa901e0e96aee4abd46330e72876b1f6121d84de5b9d323a619d3025e11194c",
        &"1".repeat(64),
    );
    let reasons = vec![
        format!("the receipt records mappings [{MAPPINGS}, {other}], not the launched {MAPPINGS}"),
        "role owner uncredited by its evidence: the role's cases record different values for ['mappings']".to_owned(),
    ];
    let expected = member(launch_row("the launched identity"), "expected");
    assert_eq!(launched_over(&later, expected), Ok(reasons));
}

/// An integer `revision` or `episode` that the receipt and the identity both hold compares equal
/// under Python's `!=` check, so `judge_launch` returns no reason.
#[test]
fn the_same_integer_on_both_sides_gives_no_identity_reason() {
    for name in ["revision", "episode"] {
        let receipt = stopped_with(name, parsed("1"));
        let expected = identity_with(name, parsed("1"));
        assert_eq!(launched_over(&receipt, &expected), Ok(Vec::new()), "{name}");
    }
}

/// U+0378, unassigned in Unicode 13.0, stands as itself in the reasons where the script's lines
/// write `\u0378`.
#[test]
fn an_unassigned_code_point_is_written_as_itself() {
    let script = [
        "the receipt names profile 'spdk-volume-stop', not the launched '\\u0378'",
        "the manifest declares no profile '\\u0378'",
    ];
    let expected = identity_with("profile", Value::String(Text::from("\u{378}")));
    let reasons = script.map(|line| line.replace("\\u0378", "\u{378}"));
    assert_eq!(
        launched_over(receipt("stopped-owner"), &expected),
        Ok(reasons.to_vec())
    );
}
