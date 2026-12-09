//! Scope rows retain declaration order, including identical text reached from different roots.
//! Each tree supplies files and two sets of expectations: `(package, roots)` and
//! `(id, package, scopes)`. Either result may be a fault. A trailing result and reason
//! identify a difference. `native link limit` selects the alternate on ELOOP and
//! `native directory traversal` on ENOTDIR. When mode-zero files open, the readable
//! control supplies expectations for the planted tree.

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use crate::json::{self, Object, Value};
use crate::ownership::PathError;
use crate::paths::tests::Scratch;

use super::module_scopes;
use super::roots::crate_roots;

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

fn expected<'a>(top: &Path, same: &'a Value, diff: &'a [Value]) -> &'a Value {
    match diff {
        [] => same,
        [value, reason] if string(reason) == "native link limit" => {
            match top.join("crates/tree/src/part0").canonicalize() {
                Ok(_) => same,
                Err(e) => {
                    assert_eq!(e.raw_os_error(), Some(libc::ELOOP));
                    value
                }
            }
        }
        [value, reason] if string(reason) == "native directory traversal" => {
            match top.join("crates/tree/src/part").canonicalize() {
                Ok(_) => same,
                Err(e) => {
                    assert_eq!(e.raw_os_error(), Some(libc::ENOTDIR));
                    value
                }
            }
        }
        [value, reason]
            if matches!(
                string(reason),
                "literal crate name"
                    | "Unicode letter added after Python 3.9"
                    | "module depth limit"
                    | "entry kind asked by an overlong path"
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
        let result = crate_roots(&top.join("crates").join(package)).map(|roots| {
            roots
                .into_iter()
                .map(|(name, text)| strings([name.into(), text]))
                .collect()
        });
        compare(result, top, expected(top, same, diff), package);
    }
    for row in array(field(tree, "rows")) {
        let [id, package, same, diff @ ..] = array(row) else {
            panic!("bad scope row")
        };
        let expected = expected(top, same, diff);
        let result = module_scopes(top, string(id), string(package).as_ref()).map(|scopes| {
            scopes
                .into_iter()
                .map(|s| strings([s.crate_name.into_string().unwrap(), s.root.into(), s.text]))
                .collect()
        });
        compare(result, top, expected, &format!("{package:?} {id:?}"));
    }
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

#[test]
fn recorded_scopes_name_the_verifier_functions_they_exercise() {
    let doc = recorded();
    let provenance = field(&doc, "recording");
    let verifier = "scripts/verify-receipts.py";
    assert_eq!(string(field(provenance, "script")), verifier);
    let texts = field(provenance, "texts");
    assert_eq!(object(texts).len(), 3);
    for (script, counts) in [(verifier, [16, 6, 2]), ("scripts/judge-rc11.py", [1, 2, 0])] {
        let source = fs::read_to_string(checkout().join(script)).unwrap();
        let pinned = field(texts, script);
        let kinds = [
            ("functions", Pinned::Function),
            ("assignments", Pinned::Assignment),
            ("classes", Pinned::Class),
        ];
        for ((member, kind), count) in kinds.into_iter().zip(counts) {
            let digests = object(field(pinned, member));
            assert_eq!(digests.len(), count, "{script} {member}");
            for (name, digest) in digests.iter() {
                let text = pinned_text(&source, kind, name.to_str().unwrap());
                assert_eq!(
                    crate::python::hexdigest(text.as_bytes()),
                    string(digest),
                    "{script} {name}"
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
    let scopes = module_scopes(checkout(), test, "kestrike".as_ref()).unwrap();
    assert!(
        scopes.first().is_some_and(|scope| scope
            .text
            .contains("fn concurrent_entrants_elect_one_native_initializer()")),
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
fn a_crate_root_keeps_the_line_of_an_include_whose_file_cannot_be_read() {
    check_named("includes");
}

#[test]
fn file_layout_attributes_and_faults_select_the_recorded_scopes() {
    let doc = recorded();
    let trees = array(field(&doc, "trees"));
    assert_eq!(trees.len(), 25);
    for tree in trees {
        if !matches!(string(field(tree, "tree")), "declarations" | "includes") {
            check(tree, trees);
        }
    }
}

#[test]
fn every_qualified_include_uses_its_sibling_only_at_a_code_semicolon() {
    let scratch = Scratch::new("qualified-include");
    let src = scratch.0.join("src");
    fs::create_dir(&src).unwrap();
    let calls = ["", "core::", "std::", "::", "::core::", "::std::"]
        .map(|prefix| format!("\t{prefix}include!(\"part\");\n"))
        .concat();
    let quoted = format!("r#\"\n{calls}\"#\n");
    let comment = format!("/*\n{calls}*/\n");
    let body = format!("{quoted}{calls}{comment}");
    File::create_new(src.join("lib.rs"))
        .unwrap()
        .write_all(body.as_bytes())
        .unwrap();
    assert_eq!(crate_roots(&scratch.0).unwrap(), [("lib.rs", body)]);
    File::create_new(src.join("part"))
        .unwrap()
        .write_all(b"read")
        .unwrap();
    assert_eq!(
        crate_roots(&scratch.0).unwrap(),
        [("lib.rs", format!("{quoted}{}{comment}", "read\n".repeat(6)))]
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
    let result = module_scopes(&top, "entry::group::mapped::x", "example".as_ref()).unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].text, "link parent");
}

#[test]
fn a_denied_package_lookup_ends_wildcard_enumeration_in_directory_order() {
    let scratch = Scratch::new("package-permissions");
    let top = &scratch.0;
    let crates = top.join("crates");
    fs::create_dir(&crates).unwrap();
    for name in ["a", "b"] {
        let package = top.join(name).join("pkg");
        fs::create_dir_all(package.join("src")).unwrap();
        File::create_new(package.join("src/lib.rs")).unwrap();
        symlink(package, crates.join(name)).unwrap();
    }
    let selected = || module_scopes(top, "root", "*".as_ref()).unwrap();
    let complete = selected();
    assert_eq!(complete.len(), 2);
    let first = fs::read_dir(&crates)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    let parent = top.join(&first);
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o000)).unwrap();
    let status = fs::metadata(crates.join(&first));
    let limited = module_scopes(top, "root", "*".as_ref());
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    match status {
        Ok(_) => assert_eq!(limited.unwrap(), complete),
        Err(e) => {
            assert_eq!(e.kind(), ErrorKind::PermissionDenied);
            assert!(limited.unwrap().is_empty());
        }
    }
    assert_eq!(selected(), complete);
}

#[cfg(target_os = "linux")]
#[test]
fn wildcard_package_names_can_select_a_single_package_again() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("package-order");
    let names = [
        OsStr::new("a"),
        OsStr::from_bytes(b"\xff"),
        OsStr::new("😀"),
    ];
    for name in names {
        let src = scratch.0.join("crates").join(name).join("src");
        fs::create_dir_all(&src).unwrap();
        File::create_new(src.join("lib.rs")).unwrap();
    }
    let all = module_scopes(&scratch.0, "x", "*".as_ref()).unwrap();
    assert_eq!(
        all.iter()
            .map(|s| s.crate_name.as_os_str())
            .collect::<Vec<_>>(),
        names
    );
    for scope in &all {
        assert_eq!(
            module_scopes(&scratch.0, "x", &scope.crate_name).unwrap(),
            std::slice::from_ref(scope)
        );
    }
    let literal = scratch.0.join("crates/*/src");
    fs::create_dir_all(&literal).unwrap();
    File::create_new(literal.join("main.rs")).unwrap();
    let both = module_scopes(&scratch.0, "x", "*".as_ref()).unwrap();
    assert_eq!(both[0].crate_name, "*");
    assert_eq!(both[0].root, "main.rs");
    assert_eq!(both[1..], all);
}

#[test]
fn an_include_accepts_the_last_byte_at_its_limit() {
    let scratch = Scratch::new("include-bound");
    let source = scratch.0.join("src");
    fs::create_dir(&source).unwrap();
    let call = "include!(\"part\");";
    File::create_new(source.join("lib.rs"))
        .unwrap()
        .write_all(call.as_bytes())
        .unwrap();
    let mut file = File::create_new(source.join("part")).unwrap();
    let size = 8 << 20;
    file.set_len(size - 1).unwrap();
    std::io::Seek::seek(&mut file, std::io::SeekFrom::End(0)).unwrap();
    file.write_all(b"x").unwrap();
    let roots = crate_roots(&scratch.0).unwrap();
    assert_eq!(roots[0].1.len() as u64, size);
    assert!(roots[0].1.ends_with('x'));
    file.write_all(b"y").unwrap();
    assert_eq!(
        crate_roots(&scratch.0).unwrap(),
        [("lib.rs", call.to_owned())]
    );
}
