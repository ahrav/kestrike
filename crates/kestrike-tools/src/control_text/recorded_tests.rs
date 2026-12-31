//! Each tree supplies files and two sets of expectations: `(package, roots)` and
//! `(id, package, scopes)`, the scopes of the library's root and behind them those of the binary's,
//! each in its declarations' order. Either result may be a fault. A trailing result and reason
//! identify a difference. When mode-zero files open, the readable
//! control supplies expectations for the planted tree.
//!
//! The recorded program searched both roots of a package in one walk and read some forms by
//! their spelling, as an include by another name than `::core::include!` or two files of one
//! module. The rows are the ones that a lookup from each root answers as that program did.

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use crate::json::{self, Object, Value};
use crate::ownership::PathError;
use crate::paths::tests::Scratch;

use super::roots::placed_root;
use super::walk::{Declared, Start, constant_gate, scopes_from};

pub(super) fn object(value: &Value) -> &Object {
    let Value::Object(v) = value else {
        panic!("expected object: {value:?}")
    };
    v
}
pub(super) fn array(value: &Value) -> &[Value] {
    let Value::Array(v) = value else {
        panic!("expected array: {value:?}")
    };
    v
}
pub(super) fn string(value: &Value) -> &str {
    let Value::String(v) = value else {
        panic!("expected string: {value:?}")
    };
    v.to_str().unwrap()
}
pub(super) fn number(value: &Value) -> u64 {
    let Value::Integer(v) = value else {
        panic!("expected integer: {value:?}")
    };
    v.to_string().parse().unwrap()
}
pub(super) fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
    object(value).get(name).unwrap()
}
fn strings(values: impl IntoIterator<Item = String>) -> Value {
    Value::Array(
        values
            .into_iter()
            .map(|s| Value::String(s.into()))
            .collect(),
    )
}
pub(super) fn recorded() -> Value {
    json::parse_unique(include_str!("recorded.json")).unwrap()
}

fn sparse_file(path: &Path, size: &Value) -> std::io::Result<()> {
    let length = match size {
        Value::Integer(value) => value.to_string().parse::<u64>().ok(),
        _ => None,
    };
    let length = length
        .filter(|&n| n <= (8 << 20) + 1)
        .ok_or(ErrorKind::InvalidInput)?;
    File::create_new(path)?.set_len(length)
}

#[test]
fn a_sparse_fixture_validates_its_limit_before_creating_the_file() {
    let scratch = Scratch::new("sparse-fixture");
    let path = scratch.0.join("file");
    for value in ["8388610", "-1", "true"] {
        let size = json::parse_unique(value).unwrap();
        assert_eq!(
            sparse_file(&path, &size).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(fs::metadata(&path).unwrap_err().kind(), ErrorKind::NotFound);
    }
    sparse_file(&path, &json::parse_unique("8388609").unwrap()).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().len(), 8388609);
}

pub(super) fn plant(top: &Path, tree: &Value) -> bool {
    let mut reads_mode_zero = false;
    for (path, data) in object(field(tree, "files")).iter() {
        let path = top.join(path.to_str().unwrap());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        if let Value::String(text) = data {
            File::create_new(path)
                .unwrap()
                .write_all(text.to_str().unwrap().as_bytes())
                .unwrap();
            continue;
        }
        let obj = object(data);
        if let Some(target) = obj.get("link") {
            symlink(string(target), path).unwrap();
        } else if obj.get("directory") == Some(&Value::Bool(true)) {
            fs::create_dir(path).unwrap();
        } else if let Some(body) = obj.get("unreadable") {
            let mut file = File::create_new(&path).unwrap();
            file.write_all(string(body).as_bytes()).unwrap();
            file.set_permissions(fs::Permissions::from_mode(0o000))
                .unwrap();
            reads_mode_zero = match File::open(path) {
                Ok(_) => true,
                Err(e) if e.kind() == ErrorKind::PermissionDenied => false,
                Err(e) => panic!("mode-zero probe: {e}"),
            };
        } else if let Some(size) = obj.get("length") {
            sparse_file(&path, size).unwrap();
        } else {
            let bytes: Vec<u8> = array(field(data, "bytes"))
                .iter()
                .map(|n| u8::try_from(number(n)).unwrap())
                .collect();
            File::create_new(path).unwrap().write_all(&bytes).unwrap();
        }
    }
    reads_mode_zero
}

/// The scopes that `id` reaches from the library's root of `package` and from the binary's, each
/// with its root.
fn scopes(top: &Path, id: &str, package: &str) -> Result<Vec<(&'static str, String)>, PathError> {
    let mut found = Vec::new();
    for (root, start) in [("lib.rs", Start::Library), ("main.rs", Start::Binary)] {
        let (declared, gate) = (&mut Declared::default(), &mut constant_gate);
        let texts = scopes_from(top, id, package.as_ref(), start, declared, gate)?;
        found.extend(
            texts
                .into_iter()
                .map(|text| (root, text.unwrap_or_default())),
        );
    }
    Ok(found)
}

/// The text of each root of `package`, the library's and the binary's, with its includes.
fn roots(package: &Path) -> Result<Vec<(&'static str, String)>, PathError> {
    let mut found = Vec::new();
    for binary in [false, true] {
        let root = placed_root(package, binary)?;
        found.extend(root.map(|(name, root)| (name, root.text)));
    }
    Ok(found)
}

fn compare(result: Result<Vec<Value>, PathError>, top: &Path, expected: &Value, label: &str) {
    match result {
        Ok(scopes) => assert_eq!(&Value::Array(scopes), expected, "{label}"),
        Err(e) => {
            assert_eq!(
                e.path(),
                top.join(string(field(expected, "file"))),
                "{label}"
            );
            match string(field(expected, "rust")) {
                "InvalidData" => assert_eq!(e.error().kind(), ErrorKind::InvalidData, "{label}"),
                "PermissionDenied" => {
                    assert_eq!(e.error().kind(), ErrorKind::PermissionDenied, "{label}")
                }
                "DepthLimit" => {
                    assert_eq!(e.error().kind(), ErrorKind::InvalidData, "{label}");
                    assert_eq!(
                        e.error().to_string(),
                        "module path reaches the depth limit of 128",
                        "{label}"
                    );
                }
                "ENAMETOOLONG" => assert_eq!(
                    e.error().raw_os_error(),
                    Some(libc::ENAMETOOLONG),
                    "{label}"
                ),
                kind => panic!("unexpected error kind {kind}"),
            }
        }
    }
}

fn expected<'a>(same: &'a Value, diff: &'a [Value]) -> &'a Value {
    match diff {
        [] => same,
        [value, reason]
            if matches!(
                string(reason),
                "literal crate name"
                    | "Unicode letter added after Python 3.9"
                    | "module depth limit"
            ) =>
        {
            value
        }
        _ => panic!("bad difference"),
    }
}

/// `padded` makes a directory under `base` and returns it beside a spelling of the same directory
/// that is `length` bytes long: `./` components fill the spelling ahead of the directory's name.
pub(super) fn padded(base: &Path, length: usize) -> (PathBuf, PathBuf) {
    let base = base.to_str().unwrap();
    let rest = length - base.len() - 1;
    let name = if rest % 2 == 1 { "t" } else { "tt" };
    let real = Path::new(base).join(name);
    fs::create_dir(&real).unwrap();
    let fill = "./".repeat((rest - name.len()) / 2);
    let spelled = PathBuf::from(format!("{base}/{fill}{name}"));
    assert_eq!(spelled.as_os_str().len(), length);
    (real, spelled)
}

fn check(tree: &Value, trees: &[Value]) {
    let scratch = Scratch::new("module-scopes");
    let (planted, top) = match object(tree).get("top") {
        Some(length) => padded(&scratch.0, usize::try_from(number(length)).unwrap()),
        None => (scratch.0.clone(), scratch.0.clone()),
    };
    let top = &top;
    let tree = if plant(&planted, tree) {
        trees
            .iter()
            .find(|t| string(field(t, "tree")) == "modes-readable")
            .unwrap()
    } else {
        tree
    };
    for row in array(field(tree, "roots")) {
        let [package, same, diff @ ..] = array(row) else {
            panic!("bad root row")
        };
        let package = string(package);
        let result = roots(&top.join("crates").join(package)).map(|roots| {
            roots
                .into_iter()
                .map(|(name, text)| strings([name.into(), text]))
                .collect()
        });
        compare(result, top, expected(same, diff), package);
    }
    for row in array(field(tree, "rows")) {
        let [id, package, same, diff @ ..] = array(row) else {
            panic!("bad scope row")
        };
        let expected = expected(same, diff);
        let (id, package) = (string(id), string(package));
        let result = scopes(top, id, package).map(|scopes| {
            let row = |(root, text): (&str, String)| strings([package.into(), root.into(), text]);
            scopes.into_iter().map(row).collect()
        });
        compare(result, top, expected, &format!("{package:?} {id:?}"));
    }
}

/// `path`, a planted file's path below its scratch tree.
///
/// # Panics
///
/// `below` panics where `path` holds a root, a prefix or a `..`, so a caller that asks it ahead of
/// a write writes no file outside its tree.
pub(super) fn below(path: &str) -> &Path {
    let path = Path::new(path);
    let plain = |part| matches!(part, std::path::Component::Normal(_));
    assert!(path.components().all(plain), "{path:?} leaves its tree");
    path
}

pub(super) fn checkout() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

/// `Pinned` identifies the kind of top-level script item whose text a recorded document pins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pinned {
    Function,
    Assignment,
    Class,
}

/// `pinned_text` returns the text of the top-level item `name` of `script`: its first line and
/// each following indented or blank line.
/// For functions, `pinned_text` also includes decorator lines directly above the
/// `def` line. `pinned_text` panics unless exactly one item matches `kind` and `name`.
pub(crate) fn pinned_text<'a>(script: &'a str, kind: Pinned, name: &str) -> &'a str {
    let heads = match kind {
        Pinned::Function => vec![format!("def {name}(")],
        Pinned::Assignment => vec![format!("{name} = ")],
        Pinned::Class => vec![format!("class {name}("), format!("class {name}:")],
    };
    let mut starts = heads
        .iter()
        .flat_map(|head| script.match_indices(head.as_str()))
        .map(|(i, _)| i)
        .filter(|&i| i == 0 || script.as_bytes()[i - 1] == b'\n');
    let start = starts
        .next()
        .unwrap_or_else(|| panic!("missing {kind:?}: {name}"));
    assert!(starts.next().is_none(), "duplicate {kind:?}: {name}");
    let decorators: usize = script[..start]
        .split_inclusive('\n')
        .rev()
        .take_while(|line| kind == Pinned::Function && line.starts_with('@'))
        .map(str::len)
        .sum();
    let mut lines = script[start..].split_inclusive('\n');
    let header = lines.next().unwrap();
    let body: usize = lines
        .take_while(|line| line.starts_with([' ', '\t']) || line.trim_ascii().is_empty())
        .map(str::len)
        .sum();
    &script[start - decorators..start + header.len() + body]
}

/// The recording pins three counts per script, functions, assignments and classes, and each pin holds a
/// digest of 64 lowercase hexadecimal digits; the case checks them from the recording alone.
#[test]
fn the_recording_names_its_script_and_its_pinned_texts() {
    let doc = recorded();
    let provenance = field(&doc, "recording");
    let verifier = "scripts/verify-receipts.py";
    assert_eq!(string(field(provenance, "script")), verifier);
    let texts = field(provenance, "texts");
    assert_eq!(object(texts).len(), 3);
    for (script, counts) in [(verifier, [16, 6, 2]), ("scripts/judge-rc11.py", [1, 2, 0])] {
        let pinned = field(texts, script);
        for (member, count) in ["functions", "assignments", "classes"]
            .into_iter()
            .zip(counts)
        {
            let digests = object(field(pinned, member));
            assert_eq!(digests.len(), count, "{script} {member}");
            for (name, digest) in digests.iter() {
                assert!(
                    crate::measure::sha256::is_hex(string(digest)),
                    "{script} {name:?}"
                );
            }
        }
    }
}

#[test]
fn a_definition_digest_covers_the_body_up_to_the_next_top_level_line() {
    let original = "LIMIT = 8\n@cache\ndef selected(x=LIMIT):\n    if x:\n        return 1\n\n    return 0\n\n@final\nclass Fault(Exception):\n    pass\ndef other():\n    return 2\nTABLE = (\n    1,\n)\n";
    let body = pinned_text(original, Pinned::Function, "selected");
    assert_eq!(
        body,
        "@cache\ndef selected(x=LIMIT):\n    if x:\n        return 1\n\n    return 0\n\n"
    );
    let changed = |from: &str, to: &str| {
        pinned_text(&original.replace(from, to), Pinned::Function, "selected").to_owned()
    };
    assert_eq!(changed("return 2", "return 3"), body);
    assert_eq!(changed("LIMIT = 8", "LIMIT = 9"), body);
    assert_ne!(changed("return 0", "return 3"), body);
    assert_ne!(changed("@cache", "@lru_cache"), body);
    assert_eq!(
        pinned_text(original, Pinned::Assignment, "LIMIT"),
        "LIMIT = 8\n"
    );
    assert_eq!(
        pinned_text(original, Pinned::Class, "Fault"),
        "class Fault(Exception):\n    pass\n"
    );
    assert_eq!(
        pinned_text(original, Pinned::Function, "other"),
        "def other():\n    return 2\n"
    );
    assert_eq!(
        pinned_text(original, Pinned::Assignment, "TABLE"),
        "TABLE = (\n    1,\n"
    );
}

#[test]
#[should_panic(expected = "missing Assignment: selected")]
fn a_pinned_name_of_another_kind_is_refused() {
    let script = "def selected():\n    return 0\n";
    assert_eq!(pinned_text(script, Pinned::Function, "selected"), script);
    pinned_text(script, Pinned::Assignment, "selected");
}

#[test]
fn a_path_attribute_moves_a_test_module_into_its_file() {
    let test = "native::env::init_tests::concurrent_entrants_elect_one_native_initializer";
    let scopes = scopes(checkout(), test, "kestrike").unwrap();
    assert!(
        scopes.first().is_some_and(
            |(_, text)| text.contains("fn concurrent_entrants_elect_one_native_initializer()")
        ),
        "the fully resolved scope for {test} must contain the initializer test"
    );
}

fn check_named(name: &str) {
    let doc = recorded();
    let trees = array(field(&doc, "trees"));
    let tree = trees
        .iter()
        .find(|t| string(field(t, "tree")) == name)
        .unwrap();
    check(tree, trees);
}

#[test]
fn a_witness_resolves_only_through_declarations_from_the_crate_root() {
    check_named("declarations");
}

#[test]
fn file_layout_attributes_and_faults_select_the_recorded_scopes() {
    let doc = recorded();
    let trees = array(field(&doc, "trees"));
    assert_eq!(trees.len(), 17);
    for tree in trees {
        if string(field(tree, "tree")) != "declarations" {
            check(tree, trees);
        }
    }
}

#[test]
fn an_include_uses_its_sibling_only_at_a_code_semicolon() {
    let scratch = Scratch::new("qualified-include");
    let src = scratch.0.join("src");
    fs::create_dir(&src).unwrap();
    let quoted = ["", "core::", "std::", "::", "::core::", "::std::"]
        .map(|prefix| format!("\t{prefix}include!(\"none\");\n"))
        .concat();
    let quoted = format!("const S: &str = r#\"\n{quoted}\"#;\n/*\n{quoted}*/\n");
    let calls = "\t::core::include!(\"part\");\n".repeat(2);
    fs::write(src.join("lib.rs"), format!("{quoted}{calls}{quoted}")).unwrap();
    fs::write(src.join("part"), "fn read() {}").unwrap();
    let read = "fn read() {}\n".repeat(2);
    assert_eq!(
        roots(&scratch.0).unwrap(),
        [("lib.rs", format!("{quoted}{read}{quoted}"))]
    );
}

#[test]
fn a_path_override_resolves_relative_to_the_file_or_inline_directory() {
    let scratch = Scratch::new("override");
    let top = scratch.0.join("checkout");
    let src = top.join("crates/example/src");
    fs::create_dir_all(&src).unwrap();
    let shared = scratch.0.join("shared");
    fs::create_dir_all(shared.join("elsewhere/leaf")).unwrap();
    symlink("elsewhere/leaf", shared.join("nested")).unwrap();
    let target = shared.join("other.rs");
    let body = format!("#[path = \"{}\"] mod entry;\n", target.display());
    File::create_new(src.join("lib.rs"))
        .unwrap()
        .write_all(body.as_bytes())
        .unwrap();
    File::create_new(target)
        .unwrap()
        .write_all(b"#[path=\"nested\"] mod group {\n#[path=\"../end.rs\"] mod mapped;\n}\n")
        .unwrap();
    File::create_new(shared.join("end.rs"))
        .unwrap()
        .write_all(b"end")
        .unwrap();
    File::create_new(shared.join("elsewhere/end.rs"))
        .unwrap()
        .write_all(b"link parent")
        .unwrap();
    let result = scopes(&top, "entry::group::mapped::x", "example").unwrap();
    assert_eq!(result, [("lib.rs", "link parent".to_owned())]);
}

#[test]
fn an_include_accepts_the_last_byte_at_its_limit() {
    let scratch = Scratch::new("include-bound");
    let source = scratch.0.join("src");
    fs::create_dir(&source).unwrap();
    let call = "::core::include!(\"part\");";
    File::create_new(source.join("lib.rs"))
        .unwrap()
        .write_all(call.as_bytes())
        .unwrap();
    let mut file = File::create_new(source.join("part")).unwrap();
    let size = 8 << 20;
    file.set_len(size - 1).unwrap();
    std::io::Seek::seek(&mut file, std::io::SeekFrom::End(0)).unwrap();
    file.write_all(b"x").unwrap();
    let found = roots(&scratch.0).unwrap();
    assert_eq!(found[0].1.len() as u64, size);
    assert!(found[0].1.ends_with('x'));
    file.write_all(b"y").unwrap();
    let fault = roots(&scratch.0).unwrap_err();
    assert_eq!(fault.path(), source.join("part"));
    assert_eq!(fault.error().kind(), ErrorKind::InvalidData);
}
