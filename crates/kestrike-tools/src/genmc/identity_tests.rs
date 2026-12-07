use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::{Host, check_identity};
use crate::environ::Environ;
use crate::genmc::command::command;
use crate::genmc::refusal::{Error, parse_json};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("identity_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

const CASES: [&str; 5] = [
    "test_the_declared_toolchain_is_admitted_and_each_drift_is_refused",
    "test_a_shared_llvm_replaced_after_the_build_is_refused",
    "test_a_rustc_that_reports_another_identity_is_refused",
    "test_a_libllvm_bound_elsewhere_at_run_time_is_refused",
    "composed",
];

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

fn count(value: &Value) -> u32 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a count fits a u32"),
        other => panic!("an integer, not {other:?}"),
    }
}

fn rows() -> impl Iterator<Item = &'static Object> {
    items(at(&RECORDED, "rows")).iter().map(members)
}

fn with_top(text: &[u8], top: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.windows(5).position(|window| window == b"{top}") {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(top.as_os_str().as_bytes());
        rest = &rest[at + 5..];
    }
    out.extend_from_slice(rest);
    out
}

fn without_top(bytes: &[u8], top: &Path) -> Vec<u8> {
    let top = top.as_os_str().as_bytes();
    let mut out = Vec::new();
    let mut rest = bytes;
    while let Some(at) = rest.windows(top.len()).position(|window| window == top) {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(b"{top}");
        rest = &rest[at + top.len()..];
    }
    out.extend_from_slice(rest);
    out
}

/// `bytes` is the content of a recorded file under `top`: a text's UTF-8 bytes with `{top}` replaced, or
/// decoded `hex` bytes. For objects, `bytes` decodes `hex` when present and otherwise recursively
/// decodes `text`.
fn bytes(spec: &Value, top: &Path) -> Vec<u8> {
    match spec {
        Value::String(_) => with_top(utf8(spec).as_bytes(), top),
        Value::Object(form) if form.get("hex").is_some() => {
            let hex = utf8(at(form, "hex")).as_bytes();
            hex.chunks(2)
                .map(|pair| {
                    let pair = std::str::from_utf8(pair).expect("hex digits are ASCII");
                    u8::from_str_radix(pair, 16).expect("a pair of hex digits")
                })
                .collect()
        }
        Value::Object(form) => bytes(at(form, "text"), top),
        other => panic!("a file's content, not {other:?}"),
    }
}

/// `place` makes each missing parent of `path` with mode 0700, then the file, directory or link that
/// `spec` records, with `{top}` replaced in a text and a link's target. A file takes mode 0600, or the
/// spec's own mode of 0, 0600, 0644 or 0755, set through its open handle after the write.
///
/// # Panics
///
/// `place` panics on a link whose target is neither one component nor a path under `top`, and on
/// another mode.
fn place(path: &Path, spec: &Value, top: &Path) {
    let parent = path.parent().expect("a placed file has a parent");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .expect("the parents are made");
    if let Value::Object(form) = spec {
        if let Some(target) = form.get("link") {
            let target = PathBuf::from(OsString::from_vec(with_top(utf8(target).as_bytes(), top)));
            let under = target
                .strip_prefix(top)
                .is_ok_and(|below| relative(below).is_some());
            assert!(
                under || (relative(&target).is_some() && target.components().count() == 1),
                "a recorded link leads to one name or under the top, not {target:?}"
            );
            symlink(target, path).expect("the link is made");
            return;
        }
        if form.get("directory").is_some() {
            DirBuilder::new()
                .mode(0o700)
                .create(path)
                .expect("the directory is made");
            if let Some(mode) = form.get("mode") {
                let mode = count(mode);
                assert!(
                    [0o500, 0o700].contains(&mode),
                    "a recorded directory's mode is 0500 or 0700, not {mode:o}"
                );
                fs::set_permissions(path, Permissions::from_mode(mode))
                    .expect("the directory's mode is set");
            }
            return;
        }
    }
    let mode = match spec {
        Value::Object(form) if form.get("mode").is_some() => count(at(form, "mode")),
        _ => 0o600,
    };
    assert!(
        [0, 0o600, 0o644, 0o755].contains(&mode),
        "a recorded mode is 0, 0600, 0644 or 0755, not {mode:o}"
    );
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the file is made");
    file.write_all(&bytes(spec, top))
        .expect("the file is written");
    file.set_permissions(Permissions::from_mode(mode))
        .expect("the mode is set");
}

/// `relative` returns `path` where each of its components is a normal name, and `None` for an empty
/// path, an absolute one, or one with a `.` or `..` component.
fn relative(path: &Path) -> Option<&Path> {
    let normal = path
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    (normal && path.components().next().is_some()).then_some(path)
}

fn content(bytes: &[u8], top: &Path) -> Value {
    let bytes = without_top(bytes, top);
    match String::from_utf8(bytes) {
        Ok(text) => Value::String(text.into()),
        Err(error) => {
            let mut form = Object::new();
            form.insert(
                "hex",
                Value::String(crate::python::hex(error.as_bytes()).into()),
            );
            Value::Object(form)
        }
    }
}

/// `listing` is what stands at `path` in the recorded form: `null` for nothing, a file's content, or a
/// directory's entries by name, with a link to a directory followed at `path` itself.
fn listing(path: &Path, top: &Path) -> Value {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Value::Null,
        Err(error) => panic!("{}: {error}", path.display()),
        Ok(_) => {}
    }
    if fs::metadata(path).is_ok_and(|found| found.is_dir()) {
        Value::Object(entries(path, top))
    } else {
        content(&fs::read(path).expect("the file reads"), top)
    }
}

fn entries(directory: &Path, top: &Path) -> Object {
    let mut names: Vec<OsString> = fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| entry.expect("the directory lists").file_name())
        .collect();
    names.sort_unstable();
    let mut found = Object::new();
    for name in names {
        let path = directory.join(&name);
        let kind = fs::symlink_metadata(&path).expect("the entry has a status");
        let value = if kind.file_type().is_symlink() {
            let target = fs::read_link(&path).expect("the link reads");
            let mut form = Object::new();
            form.insert("link", content(target.as_os_str().as_bytes(), top));
            Value::Object(form)
        } else if kind.is_dir() {
            let mut form = Object::new();
            form.insert("directory", Value::Object(entries(&path, top)));
            Value::Object(form)
        } else {
            content(&fs::read(&path).expect("the file reads"), top)
        };
        found.insert(name.to_str().expect("a recorded name is UTF-8"), value);
    }
    found
}

#[derive(Debug, PartialEq, Eq)]
struct Ended {
    exit: u8,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// `Run` is the entry's outcome on a row beside the recorded one, both under the row's own top.
struct Run {
    entry: Ended,
    recorded: Ended,
    after: Value,
    top: PathBuf,
    _scratch: Scratch,
}

/// `argument` is a recorded argument's bytes under `top`: a text with `{top}` replaced, or a `prefix` text
/// with `{top}` replaced and the bytes of `hex` behind it, which spell an argument outside UTF-8.
fn argument(arg: &Value, top: &Path) -> Vec<u8> {
    match arg {
        Value::Object(form) => {
            let mut bytes = with_top(utf8(at(form, "prefix")).as_bytes(), top);
            bytes.extend(self::bytes(&Value::Object(form.without("prefix")), top));
            bytes
        }
        _ => with_top(utf8(arg).as_bytes(), top),
    }
}

/// `entered` places the row's files under a scratch top, calls the entry on the row's arguments and
/// environment, and lists the row's evidence path once the entry returns.
fn entered(row: &Object) -> Run {
    let scratch = Scratch::new("genmc-identity");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let mut files: Vec<(&str, &Value)> = members(at(row, "files"))
        .iter()
        .map(|(name, spec)| (name.to_str().expect("a file name is UTF-8"), spec))
        .collect();
    files.sort_unstable_by_key(|(name, _)| *name);
    for (name, spec) in files {
        place(
            &top.join(relative(Path::new(name)).expect("a recorded file name is relative")),
            spec,
            &top,
        );
    }
    let args: Vec<OsString> = items(at(row, "args"))
        .iter()
        .map(|arg| OsString::from_vec(argument(arg, &top)))
        .collect();
    let environ: Environ = members(at(row, "env"))
        .iter()
        .map(|(name, value)| {
            (
                OsString::from(name.to_str().expect("a name is UTF-8")),
                OsString::from_vec(with_top(utf8(value).as_bytes(), &top)),
            )
        })
        .collect();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = command(&top, &args, &environ, &mut stdout, &mut stderr);
    let after = listing(&top.join(utf8(at(row, "evidence"))), &top);
    let recorded = Ended {
        exit: u8::try_from(count(at(row, "exit"))).expect("an exit fits a u8"),
        stdout: bytes(at(row, "stdout"), &top),
        stderr: bytes(at(row, "stderr"), &top),
    };
    Run {
        entry: Ended {
            exit,
            stdout,
            stderr,
        },
        recorded,
        after,
        top,
        _scratch: scratch,
    }
}

/// `edited` applies the recorded edits, which rename the program in the recorded usage text.
fn edited(text: &[u8]) -> Vec<u8> {
    let mut text = String::from_utf8(text.to_vec()).expect("a usage text is UTF-8");
    for edit in items(at(members(at(&RECORDED, "recorded")), "edits")) {
        let pair = items(edit);
        text = text.replace(utf8(&pair[0]), utf8(&pair[1]));
    }
    text.into_bytes()
}

fn one_line(stderr: &[u8], kept: &[u8]) -> bool {
    stderr.starts_with(kept)
        && stderr.len() > kept.len() + 1
        && stderr.ends_with(b"\n")
        && stderr.iter().filter(|&&byte| byte == b'\n').count() == 1
}

/// `mismatch` names the row where the entry's streams and exit differ from the recorded ones beyond the
/// row's stated difference, or where the evidence holds other entries after the entry than after the
/// script.
fn mismatch(row: &Object) -> Option<String> {
    let Run {
        entry,
        recorded,
        after,
        top,
        _scratch,
    } = entered(row);
    let held = match row.get("differs").map(utf8) {
        None => entry == recorded,
        Some("u") => {
            entry
                == Ended {
                    exit: recorded.exit,
                    stdout: edited(&recorded.stdout),
                    stderr: edited(&recorded.stderr),
                }
        }
        Some("t") => {
            recorded.exit == 1
                && recorded.stderr.starts_with(b"Traceback")
                && entry.exit == 1
                && entry.stdout == recorded.stdout
                && one_line(&entry.stderr, b"judge-genmc: ")
        }
        Some("w" | "o") => {
            let kept = with_top(utf8(at(row, "kept")).as_bytes(), &top);
            let errno = String::from_utf8_lossy(&recorded.stderr)
                .split_once("[Errno ")
                .and_then(|(_, rest)| rest.split_once(']'))
                .map(|(number, _)| format!("(os error {number})\n"));
            entry.exit == recorded.exit
                && entry.stdout == recorded.stdout
                && recorded.stderr.starts_with(&kept)
                && one_line(&entry.stderr, &kept)
                && errno.is_none_or(|errno| entry.stderr.ends_with(errno.as_bytes()))
        }
        Some("p") => {
            let stated = bytes(at(members(at(row, "entry")), "stderr"), &top);
            entry.exit == recorded.exit
                && entry.stdout == recorded.stdout
                && entry.stderr == stated
                && recorded.stderr != stated
        }
        Some("v") => {
            let stated = members(at(row, "entry"));
            let stated = Ended {
                exit: u8::try_from(count(at(stated, "exit"))).expect("an exit fits a u8"),
                stdout: bytes(at(stated, "stdout"), &top),
                stderr: bytes(at(stated, "stderr"), &top),
            };
            entry == stated && entry != recorded
        }
        Some(other) => panic!("a stated difference of letter {other}"),
    };
    let kept = after == *at(row, "after");
    (!(held && kept)).then(|| {
        format!(
            "{}: {entry:?} leaves {}",
            utf8(at(row, "name")),
            json::line(&after)
        )
    })
}

/// `replayed` holds the entry to every row the document records for the Python case `case`.
fn replayed(case: &str) {
    let named: Vec<&Object> = rows().filter(|row| utf8(at(row, "case")) == case).collect();
    assert!(!named.is_empty(), "the document records rows of {case}");
    let failed: Vec<String> = named.into_iter().filter_map(mismatch).collect();
    assert!(failed.is_empty(), "{} rows fail: {failed:#?}", failed.len());
}

#[test]
fn the_declared_toolchain_is_admitted_and_each_drift_is_refused() {
    replayed(CASES[0]);
}

#[test]
fn a_shared_llvm_replaced_after_the_build_is_refused() {
    replayed(CASES[1]);
}

#[test]
fn a_rustc_that_reports_another_identity_is_refused() {
    replayed(CASES[2]);
}

#[test]
fn a_libllvm_bound_elsewhere_at_run_time_is_refused() {
    replayed(CASES[3]);
}

#[test]
fn the_entry_holds_every_composed_row() {
    replayed(CASES[4]);
}

#[test]
fn the_document_names_its_recording_and_each_row_its_case_and_defect() {
    let head = members(at(&RECORDED, "recorded"));
    assert_eq!(utf8(at(head, "commit")).len(), 40);
    assert_eq!(utf8(at(head, "release")), "3.9.25");
    assert_eq!(utf8(at(head, "locale")), "en_US.UTF-8");
    let scripts = members(at(head, "scripts"));
    for script in [
        "scripts/judge-genmc.py",
        "scripts/judge-rc11.py",
        "scripts/hit-gate.py",
    ] {
        assert_eq!(utf8(at(scripts, script)).len(), 40, "{script}");
    }
    assert!(utf8(at(head, "command")).contains("--no-replace-objects"));
    let differs = members(at(head, "differs"));
    let mut names: Vec<&str> = Vec::new();
    for row in rows() {
        if let Some(letter) = row.get("differs") {
            assert!(differs.get(utf8(letter)).is_some(), "{letter:?}");
        }
        assert!(CASES.contains(&utf8(at(row, "case"))), "{row:?}");
        assert!(!utf8(at(row, "defect")).is_empty(), "{row:?}");
        names.push(utf8(at(row, "name")));
    }
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "each row has a name of its own");
}

fn admitted_record(top: &Path) -> Value {
    let row = rows()
        .find(|row| utf8(at(row, "name")) == "admitted")
        .expect("the document records the admitted row");
    let text = with_top(
        utf8(at(members(at(row, "files")), "toolchain/identity.json")).as_bytes(),
        top,
    );
    parse_json(&String::from_utf8(text).expect("the admitted record is UTF-8"))
        .expect("the admitted record is JSON")
}

fn refusal(checked: Result<(), Error>) -> String {
    match checked {
        Err(Error::Refusal(refusal)) => refusal.reason().to_owned(),
        other => panic!("a refusal, not {other:?}"),
    }
}

/// The record must equal the one provisioned under the lane's toolchain before any file it names is
/// hashed. A `clang` mismatch triggers the provisioned-record refusal. Matching records reach the `rustc`
/// check, which fails because the scratch top lacks the binary.
#[test]
fn a_record_other_than_the_provisioned_one_is_refused() {
    let scratch = Scratch::new("genmc-identity");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let record = admitted_record(&top);
    let mut other = record.clone();
    if let Value::Object(members) = &mut other {
        members.insert("clang", Value::String("clang version 22.1.9".into()));
    }
    let toolchain = "/toolchain".into();
    let environ = Environ::new();
    let lane = |provisioned| Host::Lane {
        toolchain: &toolchain,
        provisioned,
        environ: &environ,
    };
    let expected = json::parse(utf8(at(
        members(at(
            rows().next().expect("the document records rows"),
            "files",
        )),
        "verification/genmc/expected.json",
    )))
    .expect("the declaration is JSON");
    assert_eq!(
        refusal(check_identity(&top, &expected, &record, &lane(&other))),
        "the toolchain record differs from the identity provisioned at /toolchain"
    );
    assert_eq!(
        refusal(check_identity(&top, &expected, &record, &lane(&record))),
        "the rustc binary changed since the recipe recorded it"
    );
}
