use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use sha1::Sha1;

use super::check_identity;
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::genmc::refusal::Error;
use crate::install_digest::install_digest;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::restart::{Start, runs_its_own_rows, started_again};
use crate::text::Text;
use crate::verus::command::tests::CUT;
use crate::verus::command::{WORDS, command};

/// The commit whose scripts the recorder ran to write the rows.
const RECORDED_AT: &str = "ae046691fcc2cc6f92bfa35e0c4aa0830c8c1bc8";

const SCRIPTS: [&str; 3] = [
    "scripts/judge-verus.py",
    "scripts/judge-rc11.py",
    "scripts/hit-gate.py",
];

const FILES: [&str; 2] = ["identity.json", "pins.txt"];

/// The recorded usage choices in `entry` text, which `expected` replaces with the entry's current
/// [`WORDS`].
const ANNOTATED_WORDS: &str = "{command,identity,reconcile}";

const SIGCHLD_IGNORED: &str =
    "judge-verus: SIGCHLD is ignored, so the child's exit cannot be read\n";

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("identity_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn members(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

fn utf8(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
}

fn head() -> &'static Object {
    members(at(&RECORDED, "recorded"))
}

fn rows() -> impl Iterator<Item = &'static Object> {
    items(at(&RECORDED, "rows")).iter().map(members)
}

fn checks() -> impl Iterator<Item = &'static Object> {
    items(at(&RECORDED, "checks")).iter().map(members)
}

fn named(rows: impl Iterator<Item = &'static Object>, name: &str) -> &'static Object {
    rows.into_iter()
        .find(|row| utf8(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the document records {name}"))
}

fn text(text: &str) -> Value {
    Value::String(Text::from(text))
}

/// `shown` writes recorded bytes as the recorder does: `{root}` in place of `root`, then the text
/// where the bytes are UTF-8 and an object of one member `hex` otherwise.
fn shown(bytes: &[u8], root: &str) -> Value {
    match String::from_utf8(replaced(bytes, root.as_bytes(), b"{root}")) {
        Ok(text) => Value::String(Text::from(text)),
        Err(error) => {
            let mut hex = Object::new();
            hex.insert("hex", text(&crate::python::hex(error.as_bytes())));
            Value::Object(hex)
        }
    }
}

fn hex_bytes(digits: &str) -> Vec<u8> {
    assert!(
        digits.len().is_multiple_of(2),
        "a hex spec holds pairs of digits"
    );
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("a pair of hex digits"))
        .collect()
}

fn replaced(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        if rest.starts_with(from) {
            out.extend_from_slice(to);
            rest = &rest[from.len()..];
        } else {
            out.push(rest[0]);
            rest = &rest[1..];
        }
    }
    out
}

fn filled(value: &Value, root: &str) -> OsString {
    let bytes = match value {
        Value::String(_) => utf8(value).as_bytes().to_vec(),
        other => hex_bytes(utf8(at(members(other), "hex"))),
    };
    OsString::from_vec(replaced(&bytes, b"{root}", root.as_bytes()))
}

fn directory(path: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn confined(name: &str) -> &Path {
    let path = Path::new(name);
    assert!(
        !name.is_empty()
            && !name.contains('\0')
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir)),
        "a recorded name stands under the row's root: {name:?}"
    );
    path
}

fn place(path: &Path, spec: &Value, root: &str) {
    directory(path.parent().expect("a placed entry has a parent"));
    let spec = members(spec);
    if let Some(target) = spec.get("link") {
        symlink(filled(target, root), path).expect("the link is placed");
    } else if spec.get("x") == Some(&Value::Bool(true)) {
        script(path, utf8(at(spec, "text")));
    } else {
        let bytes = spec.get("text").map_or_else(
            || hex_bytes(utf8(at(spec, "hex"))),
            |text| utf8(text).as_bytes().to_vec(),
        );
        fs::write(path, bytes).expect("the file is placed");
        let mode = spec.get("mode").map_or(0o644, |mode| {
            u32::try_from(count(mode)).expect("a mode fits a u32")
        });
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the mode is set");
    }
}

struct Placed {
    scratch: Scratch,
}

impl Placed {
    fn new(row: &Object) -> Self {
        let scratch = Scratch::new("verus-identity");
        let root = scratch
            .0
            .to_str()
            .expect("the scratch path is UTF-8")
            .to_owned();
        let declaration = scratch.0.join("top/verification/verus/expected.json");
        directory(declaration.parent().expect("a parent"));
        fs::write(&declaration, utf8(at(row, "expected"))).expect("the declaration is placed");
        for (name, spec) in members(at(row, "tree")).iter() {
            let name = name.to_str().expect("a tree's names are UTF-8");
            place(&scratch.0.join("install").join(confined(name)), spec, &root);
        }
        if let Some(before) = row.get("before") {
            for (name, spec) in members(before).iter() {
                place(
                    &scratch.0.join(confined(name.to_str().expect("UTF-8"))),
                    spec,
                    &root,
                );
            }
        }
        Self { scratch }
    }

    fn path(&self) -> &Path {
        &self.scratch.0
    }
}

fn environ_of(row: &Object, root: &str) -> Environ {
    members(at(row, "env"))
        .iter()
        .map(|(name, value)| {
            let name = name.to_str().expect("a variable's name is UTF-8");
            (OsString::from(name), filled(value, root))
        })
        .collect()
}

fn found(path: &Path, root: &str) -> Value {
    let status = match fs::symlink_metadata(path) {
        Ok(status) => status,
        Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) => {
            return Value::Null;
        }
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let mut entry = Object::new();
    if status.file_type().is_symlink() {
        let target = fs::read_link(path).expect("the link reads");
        entry.insert("link", shown(target.as_os_str().as_bytes(), root));
    } else if status.is_dir() {
        let mut names: Vec<String> = fs::read_dir(path)
            .expect("the directory lists")
            .map(|entry| {
                let name = entry.expect("an entry").file_name();
                name.to_str().expect("a listed name is UTF-8").to_owned()
            })
            .collect();
        names.sort();
        entry.insert(
            "directory",
            Value::Array(names.iter().map(|name| text(name)).collect()),
        );
    } else {
        entry.insert(
            "bytes",
            shown(&fs::read(path).expect("the file reads"), root),
        );
    }
    Value::Object(entry)
}

fn outcome(row: &Object, root: &Path, exit: u8, out: &[u8], err: &[u8]) -> Value {
    let shown_root = root.to_str().expect("UTF-8");
    let evidence = root.join(confined(row.get("evidence").map_or("evidence", utf8)));
    let mut outcome = Object::new();
    outcome.insert("exit", Value::Integer(Integer::from(u64::from(exit))));
    outcome.insert("stdout", shown(out, shown_root));
    outcome.insert("stderr", shown(err, shown_root));
    outcome.insert("evidence", found(&evidence, shown_root));
    for name in FILES {
        outcome.insert(name, found(&evidence.join(name), shown_root));
    }
    let started = fs::read_to_string(root.join("started")).unwrap_or_default();
    outcome.insert("started", text(&started));
    Value::Object(outcome)
}

fn performed(row: &Object, root: &Path) -> Vec<Value> {
    let shown_root = root.to_str().expect("UTF-8");
    let args: Vec<OsString> = items(at(row, "args"))
        .iter()
        .map(|arg| filled(arg, shown_root))
        .collect();
    let environ = environ_of(row, shown_root);
    (0..items(at(row, "runs")).len())
        .map(|_| {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let exit = command(&root.join("top"), &args, &environ, &mut out, &mut err);
            outcome(row, root, exit, &out, &err)
        })
        .collect()
}

fn expected(row: &Object) -> Vec<Value> {
    let entry = row.get("entry").map(members);
    items(at(row, "runs"))
        .iter()
        .map(|run| {
            let run = members(run);
            let mut expected = Object::new();
            for key in [
                "exit", "stdout", "stderr", "evidence", FILES[0], FILES[1], "started",
            ] {
                let value = entry
                    .and_then(|entry| entry.get(key))
                    .unwrap_or_else(|| at(run, key));
                let value = match value {
                    Value::String(text) if entry.is_some() => Value::String(Text::from(
                        utf8(&Value::String(text.clone()))
                            .replace(ANNOTATED_WORDS, &format!("{{{}}}", WORDS.join(",")))
                            .as_str(),
                    )),
                    other => other.clone(),
                };
                expected.insert(key, value);
            }
            Value::Object(expected)
        })
        .collect()
}

fn in_process(row: &Object) -> bool {
    row.get("cwd").is_none() && row.get("sigchld").is_none()
}

fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a count fits a u64"),
        other => panic!("an integer, not {other:?}"),
    }
}

fn reason<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.split_once(prefix).map(|(_, reason)| reason)
}

fn one_line(text: &str) -> bool {
    text.starts_with("judge-verus: ") && text.ends_with('\n') && text.matches('\n').count() == 1
}

fn shares(row: &Object) {
    let name = utf8(at(row, "name"));
    let Some(letter) = row.get("differs").map(utf8) else {
        assert!(
            row.get("entry").is_none(),
            "{name}: an entry member stands beside no letter"
        );
        return;
    };
    let recorded = members(&items(at(row, "runs"))[0]);
    let entry = members(at(row, "entry"));
    let (script, arm) = (utf8(at(recorded, "stderr")), utf8(at(entry, "stderr")));
    let exits = (count(at(recorded, "exit")), count(at(entry, "exit")));
    let held = match letter {
        "u" => {
            exits == (2, 2)
                && reason(script, "\njudge-verus.py: error: ").is_some()
                && reason(script, "\njudge-verus.py: error: ")
                    == reason(arm, "\njudge-verus: error: ")
        }
        "o" => {
            exits == (2, 2)
                && one_line(arm)
                && script.rsplit_once(": '").map(|(_, path)| path)
                    == arm.rsplit_once(": '").map(|(_, path)| path)
        }
        "w" => {
            let kept = |text: &str| {
                text.find("version.json: ")
                    .map(|end| text[..end + 14].to_owned())
            };
            exits == (2, 2) && one_line(arm) && kept(script).is_some() && kept(script) == kept(arm)
        }
        "t" => {
            exits == (1, 1)
                && script.starts_with("Traceback (most recent call last):\n")
                && one_line(arm)
        }
        "l" => exits == (2, 2) && script.replace("PosixPath(", "").replace("')", "'") == arm,
        "n" => exits == (2, 1) && script.contains("PosixPath(") && one_line(arm),
        "g" => exits == (0, 2) && arm == SIGCHLD_IGNORED,
        "b" => exits == (0, 1) && one_line(arm) && at(entry, "evidence") == &Value::Null,
        other => panic!("{name}: no stated difference has the letter {other}"),
    };
    assert!(
        held,
        "{name}: the script's {exits:?} and {script:?} and the entry's {arm:?} share what {letter} names"
    );
}

#[test]
fn a_recorded_name_outside_the_row_s_root_is_refused() {
    for name in ["../x", "/x", "a/../../x", ""] {
        assert!(
            std::panic::catch_unwind(|| confined(name)).is_err(),
            "{name:?}"
        );
    }
    assert_eq!(
        confined("evidence/pins.txt/kept"),
        Path::new("evidence/pins.txt/kept")
    );
}

#[test]
fn each_letter_is_a_stated_difference_of_the_head() {
    let differs = members(at(head(), "differs"));
    let mut letters: Vec<&str> = rows()
        .filter_map(|row| row.get("differs").map(utf8))
        .collect();
    letters.sort_unstable();
    for letter in &letters {
        assert!(
            differs.get(letter).is_some(),
            "the head states the letter {letter}"
        );
    }
    letters.dedup();
    let named: Vec<&str> = differs
        .iter()
        .map(|(letter, _)| letter.to_str().expect("UTF-8"))
        .collect();
    let mut named = named;
    named.sort_unstable();
    assert_eq!(letters, named, "each stated difference names a row");
}

fn held(row: &Object) {
    let name = utf8(at(row, "name"));
    assert!(in_process(row), "{name} runs in a process of its own");
    let placed = Placed::new(row);
    let performed = Value::Array(performed(row, placed.path()));
    assert_eq!(
        json::line(&performed),
        json::line(&Value::Array(expected(row))),
        "{name}"
    );
    shares(row);
}

fn hold(names: &[&str]) {
    for name in names {
        held(named(rows(), name));
    }
}

fn judged(row: &Object) -> Value {
    let mut result = Object::new();
    match check_identity(at(row, "expected"), at(row, "record")) {
        Ok(()) => result.insert("admitted", Value::Bool(true)),
        Err(Error::Refusal(refusal)) => {
            result.insert("refused", text(&refusal.to_string()));
            result.insert(
                "code",
                Value::Integer(Integer::from(u64::from(refusal.code().exit()))),
            );
        }
        Err(error) => panic!("{}: {error}", utf8(at(row, "name"))),
    }
    Value::Object(result)
}

fn recorded_judgment(row: &Object) -> Value {
    let mut result = Object::new();
    for key in ["admitted", "refused", "code"] {
        if let Some(value) = row.get(key) {
            result.insert(key, value.clone());
        }
    }
    Value::Object(result)
}

fn check(names: &[&str]) {
    for name in names {
        let row = named(checks(), name);
        assert_eq!(
            json::line(&judged(row)),
            json::line(&recorded_judgment(row)),
            "{name}"
        );
    }
}

const USAGE: [(&str, &str); 5] = [
    ("usage-no-option", "--evidence"),
    ("usage-verus-without-evidence", "--evidence"),
    ("usage-evidence-empty", "--evidence"),
    ("usage-evidence-without-verus", "--verus"),
    ("usage-verus-empty", "--verus"),
];

const DECLARATIONS: [&str; 7] = [
    "declaration-refused-beside-an-unreadable-install-file",
    "declaration-command-a-string",
    "declaration-a-list",
    "declaration-sources-null",
    "declaration-verified-zero",
    "declaration-command-a-lone-surrogate",
    "declaration-verus-null",
];

const OFF_THE_PIN: [&str; 4] = [
    "identity-off-the-checkout-pin",
    "identity-off-pin-one-file-changed",
    "identity-off-pin-an-executable-bit",
    "identity-off-pin-names-nothing",
];

const UNWRITTEN: [&str; 11] = [
    "identity-an-unreadable-install-file",
    "version-cannot-start",
    "solver-cannot-start",
    "version-not-utf8",
    "version-stderr-not-utf8",
    "solver-not-utf8",
    "version-json-absent",
    "version-json-no-json",
    "version-json-without-verus",
    "version-json-verus-no-object",
    "version-json-a-list",
];

fn run_of(name: &str) -> &'static Object {
    members(&items(at(named(rows(), name), "runs"))[0])
}

#[test]
fn identity_needs_evidence_then_verus() {
    for (name, option) in USAGE {
        held(named(rows(), name));
        let stderr = utf8(at(at_entry(name), "stderr"));
        assert!(
            stderr.ends_with(&format!("\njudge-verus: error: identity needs {option}\n")),
            "{name}: {stderr}"
        );
        assert_eq!(at(run_of(name), "evidence"), &Value::Null, "{name}");
    }
}

fn at_entry(name: &str) -> &'static Object {
    members(at(named(rows(), name), "entry"))
}

#[test]
fn a_refused_declaration_ends_ahead_of_the_install() {
    hold(&DECLARATIONS);
    for name in DECLARATIONS {
        let run = run_of(name);
        assert_eq!(count(at(run, "exit")), 2, "{name}");
        assert_eq!(at(run, "evidence"), &Value::Null, "{name}");
        assert_eq!(utf8(at(run, "started")), "", "{name}");
    }
}

#[test]
fn only_an_install_on_the_pin_starts_its_programs() {
    hold(&["identity-declared"]);
    assert_eq!(
        utf8(at(run_of("identity-declared"), "started")),
        "verus\nz3\n"
    );
    hold(&OFF_THE_PIN);
    for name in OFF_THE_PIN {
        let run = run_of(name);
        assert_eq!(utf8(at(run, "started")), "", "{name}");
        let pins = utf8(at(members(at(run, "pins.txt")), "bytes"));
        assert!(
            pins.starts_with("- verus None at None; None; toolchain None\n- None at "),
            "{name}: {pins}"
        );
    }
}

#[test]
fn the_record_holds_the_digest_the_verifier_path_and_the_solver_variable() {
    hold(&[
        "identity-declared",
        "identity-solver-path-elsewhere",
        "identity-solver-path-absent",
        "identity-off-pin-names-nothing",
    ]);
}

#[test]
fn the_fields_are_read_from_the_verifier_s_lines() {
    hold(&[
        "version-no-field",
        "version-a-repeated-field",
        "version-crlf-line-ends",
        "version-a-toolchain-without-a-space",
        "solver-padded",
        "version-fields-behind-unicode-spaces",
        "version-text-on-standard-error",
        "version-and-solver-exit-nonzero",
    ]);
}

#[test]
fn a_start_or_a_version_json_that_fails_writes_nothing() {
    hold(&UNWRITTEN);
    for name in UNWRITTEN {
        assert_eq!(at(run_of(name), "evidence"), &Value::Null, "{name}");
    }
}

#[test]
fn the_evidence_directory_is_made_and_its_files_replaced() {
    hold(&[
        "identity-a-second-run",
        "identity-evidence-present",
        "identity-evidence-nested-and-absent",
        "identity-evidence-a-file",
        "identity-a-link-at-identity-json",
        "identity-a-link-at-pins-txt",
        "identity-solver-path-not-utf8",
        "identity-solver-path-not-utf8-and-a-link-at-pins-txt",
        "identity-solver-path-not-utf8-and-a-directory-at-pins-txt",
        "version-json-commit-a-lone-surrogate",
        "version-json-commit-a-lone-surrogate-and-a-link-at-pins-txt",
    ]);
}

#[test]
fn a_declaration_or_version_json_nested_past_256_levels_is_refused() {
    hold(&[
        "version-json-nested-256-levels",
        "version-json-nested-257-levels",
        "version-json-nested-995-levels",
        "declaration-nested-256-levels",
        "declaration-nested-257-levels",
        "declaration-a-repeated-key-over-257-levels",
        "version-json-a-repeated-key-over-257-levels",
    ]);
}

#[test]
fn the_check_refuses_a_drifted_record_with_both_files_written() {
    let names = [
        "version-drift",
        "solver-drift",
        "version-json-without-commit",
        "version-json-commit-a-number",
        "version-json-commit-a-list",
    ];
    hold(&names);
    for name in names {
        let run = run_of(name);
        assert_eq!(count(at(run, "exit")), 2, "{name}");
        assert!(
            FILES.iter().all(|file| at(run, file) != &Value::Null),
            "{name}"
        );
    }
}

/// The verifier's stand-in rewrites `version.json` when it starts. The arm credits the record with the
/// digest it took ahead of the start and reads the rewritten file, so the record's `sha256` names a
/// tree that no longer stands, and the arm ends with 0.
#[test]
fn a_verifier_that_rewrites_version_json_is_credited_with_the_digest_taken_ahead_of_its_start() {
    let row = named(rows(), "identity-the-verifier-rewrites-version-json");
    let placed = Placed::new(row);
    let before = install_digest(&placed.path().join("install")).expect("the tree digests");
    let performed = Value::Array(performed(row, placed.path()));
    assert_eq!(
        json::line(&performed),
        json::line(&Value::Array(expected(row)))
    );
    let after = install_digest(&placed.path().join("install")).expect("the tree digests");
    let record = json::parse_unique(
        &fs::read_to_string(placed.path().join("evidence/identity.json")).expect("read"),
    )
    .expect("the record is JSON");
    let sha256 = at(members(at(members(&record), "install")), "sha256");
    assert_eq!(utf8(sha256), before.sha256());
    assert_ne!(
        after.sha256(),
        before.sha256(),
        "the start rewrote a file of the digested tree"
    );
}

#[test]
fn check_identity_refuses_an_install_off_the_pin() {
    check(&[
        "record-declared",
        "drift-install",
        "install-no-object",
        "install-absent",
        "install-without-sha256",
    ]);
}

#[test]
fn check_identity_refuses_each_member_that_differs_from_its_pin() {
    check(&[
        "drift-version",
        "drift-commit",
        "drift-toolchain",
        "platform-drift",
        "pin-equal-by-number",
        "pin-equal-to-a-boolean",
        "pin-a-number-and-its-text",
        "toolchain-repr",
        "drift-z3",
        "two-drifts-version-and-z3",
        "two-drifts-z3-and-an-empty-path",
        "z3-a-number",
        "z3-null",
        "z3-without-the-space",
        "z3-a-longer-release",
    ]);
}

#[test]
fn check_identity_refuses_a_record_that_names_no_absolute_verifier_path() {
    check(&[
        "record-a-list",
        "record-null",
        "binary-path-a-number",
        "binary-path-empty",
        "binary-no-path",
        "binary-null",
        "binary-path-bare",
        "binary-path-relative",
        "two-drifts-a-relative-path-and-the-solver-path",
    ]);
}

#[test]
fn check_identity_refuses_a_solver_path_beside_no_verifier() {
    check(&[
        "drift-solver-path-elsewhere",
        "drift-solver-path-null",
        "solver-path-at-the-root",
        "solver-path-under-two-slashes",
        "solver-path-spelled-twice",
        "solver-path-a-number",
    ]);
}

#[test]
fn every_recorded_row_and_check_is_held() {
    let mut held_rows = 0;
    for row in rows().filter(|row| in_process(row)) {
        held(row);
        held_rows += 1;
    }
    let names: Vec<&str> = checks().map(|row| utf8(at(row, "name"))).collect();
    check(&names);
    assert_eq!(
        (held_rows, names.len()),
        (62, 35),
        "the rows and checks are the reviewed set"
    );
}

#[test]
fn each_recorded_script_is_the_checkout_s_script() {
    assert_eq!(utf8(at(head(), "commit")), RECORDED_AT);
    let scripts = members(at(head(), "scripts"));
    let names: Vec<&str> = scripts
        .iter()
        .map(|(name, _)| name.to_str().expect("UTF-8"))
        .collect();
    assert_eq!(names, SCRIPTS);
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // Where `scripts/judge-verus.py` is absent, the case skips every comparison of a script's blob.
    match fs::symlink_metadata(top.join(SCRIPTS[0])) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        _ => {}
    }
    for script in SCRIPTS.into_iter().filter(|script| *script != CUT) {
        let mut file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(top.join(script))
            .unwrap_or_else(|error| panic!("{script}: {error}"));
        assert!(file.metadata().expect("a status").is_file(), "{script}");
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).expect("the script reads");
        assert_eq!(
            blob_id::<Sha1>(&bytes),
            utf8(at(scripts, script)),
            "{script}"
        );
    }
}

const ROLE_STARTED: &str = "KESTRIKE_VERUS_IDENTITY_STARTED";
const ROLE_ROW: &str = "KESTRIKE_VERUS_IDENTITY_ROW";
const ROLE_ROOT: &str = "KESTRIKE_VERUS_IDENTITY_ROOT";
const ROLE: &str =
    "a_row_of_another_working_directory_or_an_ignored_sigchld_runs_in_a_process_of_its_own";

/// A row with its own working directory or an ignored SIGCHLD runs in a test process started for it,
/// since the working directory and a signal's disposition belong to the whole process.
#[test]
fn a_row_of_another_working_directory_or_an_ignored_sigchld_runs_in_a_process_of_its_own() {
    if started_again(ROLE_STARTED).is_some() {
        let name = std::env::var(ROLE_ROW).expect("the role is given a row");
        let root = PathBuf::from(std::env::var_os(ROLE_ROOT).expect("the role is given a root"));
        let outcome = Value::Array(performed(named(rows(), &name), &root));
        fs::write(root.join("outcome.json"), json::line(&outcome)).expect("the outcome is written");
        std::process::exit(0);
    }
    let id = module_path!()
        .split_once("::")
        .map_or("", |(_, rest)| rest)
        .to_owned()
        + "::"
        + ROLE;
    let executable = std::env::current_exe().expect("the test executable");
    let own: Vec<&Object> = rows().filter(|row| !in_process(row)).collect();
    assert_eq!(own.len(), 5);
    for row in own {
        let name = utf8(at(row, "name"));
        let placed = Placed::new(row);
        let mut command = Command::new("/usr/bin/env");
        if row.get("sigchld").is_some() {
            command.arg("--ignore-signal=CHLD");
        }
        command
            .arg(&executable)
            .args([id.as_str(), "--exact", "--test-threads=1"])
            .env(ROLE_ROW, name)
            .env(ROLE_ROOT, placed.path())
            .current_dir(
                placed
                    .path()
                    .join(confined(row.get("cwd").map_or(".", utf8))),
            )
            .stdin(Stdio::null());
        let start = Start::of(&mut command, ROLE_STARTED);
        let output = command.output().expect("the role runs");
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        start.expect_taken();
        let outcome = fs::read_to_string(placed.path().join("outcome.json"))
            .expect("the role wrote its outcome");
        assert_eq!(outcome, json::line(&Value::Array(expected(row))), "{name}");
        shares(row);
    }
}

#[test]
fn the_identity_role_runs_only_with_the_token_of_its_start() {
    runs_its_own_rows(module_path!(), ROLE, ROLE_STARTED, &[], 5);
}
