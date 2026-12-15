//! Frozen cases supplement the family recordings at the run table boundary.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::case_tests::{array, fields, object, pairs, text};
use super::{Case, DISPATCH, RUN_TABLE, names_tests, recorded_tests};
use crate::json::{self, Value};
use crate::python::hexdigest;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("sweep_recorded.json");
const PROGRAM: &str = include_str!("watermark_check_recorded.json");
const FROZEN_COMMIT: &str = "89124748728a9a149164b043544583082d89f2f3";
const OVER_COMMIT: &str = "0bfaba22bc25f1423b80b7ae1a0d2228402707c0";
const RUNNER_BLOB: &str = "8747df080ea10438b2836b802fe1524cc37038d0";
/// `OVER_COMMIT` holds these blob IDs for the watermark model and check program.
const OVER_WATERMARK: [(&str, &str); 2] = [
    (
        "quint/watermark.qnt",
        "b8e4bff16e6953810bff6cfff55adac33cfc88aa",
    ),
    (
        "quint/watermark_check.py",
        "fd0a2dccd819a873031649655fdb0cd70d915ec1",
    ),
];
/// `OVER_COMMIT` holds these blob IDs for the six other paths of the overlay.
const OVER_OTHERS: [(&str, &str); 6] = [
    (
        "quint/join_check.py",
        "77f91bf5fcce4a45f8a764fa25719ee92ad4e3d7",
    ),
    (
        "quint/joins.qnt",
        "6e0766427d208b306860e9341c89b018fa850242",
    ),
    (
        "quint/preserve.qnt",
        "dfab7f6a97d35f712bcc14be6aa22c36dac5e54d",
    ),
    (
        "quint/preserve_check.py",
        "5a68f5d4ecce2706de7169b62ccec3b2192ac13b",
    ),
    (
        "quint/suffix.qnt",
        "54790127e25dac81b54c3fdfbb7812527b3c68bd",
    ),
    (
        "quint/suffix_check.py",
        "470c4c1ec6b82bcc86154e779538364ed708b53b",
    ),
];
static BLOBS: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    recorded_tests::blobs(DOCUMENT)
        .unwrap()
        .into_iter()
        .collect()
});
static OVER: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    let doc = json::parse_unique(DOCUMENT).unwrap();
    let over = object(get(get(&doc, "recorded"), "over"));
    assert_eq!(text(over.get("commit").unwrap()), OVER_COMMIT);
    let paths: Vec<_> = array(over.get("paths").unwrap()).iter().map(text).collect();
    let blobs: BTreeMap<_, _> = object(over.get("blobs").unwrap())
        .iter()
        .map(|(path, id)| (path.to_str().unwrap().to_owned(), text(id).to_owned()))
        .collect();
    assert!(blobs.keys().map(String::as_str).eq(paths.iter().copied()));
    assert!(blobs.iter().all(|(path, id)| BLOBS[path] != *id));
    blobs
});

/// For a path in `recorded.over.changed`, the sweep recording holds the blob ID of that path's changed text.
/// For the other paths in `recorded.over.paths` it holds the blob ID from `OVER_COMMIT`, and for every other
/// path the blob ID from `FROZEN_COMMIT`.
pub(super) fn frozen_blob(path: &str) -> &'static str {
    OVER.get(path).unwrap_or_else(|| &BLOBS[path])
}

#[test]
fn the_program_document_holds_the_text_of_the_blob_the_recordings_name() {
    let doc = json::parse_unique(PROGRAM).unwrap();
    let (path, second) = OVER_WATERMARK[1];
    let head = get(&doc, "recorded");
    assert_eq!(text(get(head, "path")), path);
    let over = get(head, "over");
    assert_eq!(text(get(over, "commit")), OVER_COMMIT);
    assert_eq!(text(get(over, "blob")), second);
    let lines = array(get(&doc, "lines"));
    assert!(!lines.is_empty());
    let mut program = String::new();
    for line in lines {
        let line = text(line);
        assert!(!line.contains(['\n', '\r']), "{line:?}");
        program.push_str(line);
        program.push('\n');
    }
    let id = blob_id::<sha1::Sha1>(program.as_bytes());
    assert_eq!(id, text(get(head, "blob")));
    assert_eq!(id, frozen_blob(path));
    assert_ne!(id, second);
}

pub(super) fn source_blob(top: &Path, path: &str) -> Result<String, String> {
    match fs::read(top.join(path)) {
        Ok(bytes) => Ok(blob_id::<sha1::Sha1>(&bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound && path.ends_with(".py") => BLOBS
            .get(path)
            .cloned()
            .ok_or_else(|| format!("{path}: {error}")),
        Err(error) => Err(format!("{path}: {error}")),
    }
}

#[test]
fn the_recording_binds_every_frozen_script() {
    let doc = json::parse_unique(DOCUMENT).unwrap();
    let head = get(&doc, "recorded");
    assert_eq!(text(get(head, "commit")), FROZEN_COMMIT);
    assert_eq!(text(get(head, "blob")), RUNNER_BLOB);
    assert_eq!(text(get(head, "python")), "3.9.25");
    assert_eq!(frozen_blob("quint/check.py"), RUNNER_BLOB);
    assert_eq!(OVER.len(), 8);
    let over = get(head, "over");
    let changed: Vec<_> = array(get(over, "changed")).iter().map(text).collect();
    assert!(changed.iter().all(|path| OVER.contains_key(*path)));
    assert!(changed.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(OVER.values().all(|id| {
        id.len() == 40 && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
    }));
    let second: Vec<_> = OVER_WATERMARK.into_iter().chain(OVER_OTHERS).collect();
    let mut named: Vec<_> = second.iter().map(|(path, _)| *path).collect();
    named.sort_unstable();
    assert!(named.iter().copied().eq(OVER.keys().map(String::as_str)));
    for (path, second) in second {
        assert_eq!(
            frozen_blob(path) != second,
            changed.contains(&path),
            "{path}"
        );
    }
    let native = RUN_TABLE
        .iter()
        .copied()
        .eq(DISPATCH.0.iter().map(|(name, _)| *name));
    let scripts: Vec<_> = BLOBS
        .iter()
        .filter(|(path, _)| path.ends_with(".py"))
        .collect();
    assert_eq!(scripts.len(), 49);
    for (path, expected) in scripts {
        let name = path.strip_prefix("quint/").unwrap();
        let stem = name.strip_suffix(".py").unwrap();
        assert!(
            !stem.is_empty() && stem.bytes().all(|c| c.is_ascii_lowercase() || c == b'_'),
            "{path}"
        );
        match fs::read(source().join(name)) {
            Ok(bytes) => assert_eq!(blob_id::<sha1::Sha1>(&bytes), *expected, "{path}"),
            Err(error) if native && error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => panic!("{path}: {error}"),
        }
    }
}

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn get<'a>(row: &'a Value, key: &str) -> &'a Value {
    object(row).get(key).unwrap()
}

fn identity(row: &Value) -> (&str, &str) {
    let fields = get(row, "fields");
    (text(get(fields, "family")), text(get(fields, "name")))
}

#[test]
fn the_supplement_follows_the_frozen_order_and_replays_each_native_case() {
    let rows = recorded_tests::rows(DOCUMENT, "cases").unwrap();
    assert_eq!(rows.len(), 1523);
    let ids: BTreeSet<_> = rows.iter().map(identity).collect();
    assert_eq!(ids.len(), rows.len());
    let names = names_tests::rows("names");
    let order = names.iter().map(|row| {
        let [family, name] = array(row) else {
            panic!("expected a family and case name: {row:?}");
        };
        (text(family), text(name))
    });
    assert!(
        rows.iter()
            .map(identity)
            .eq(order.filter(|id| ids.contains(id)))
    );

    for row in &rows {
        let declaration = get(row, "fields");
        assert_eq!(object(declaration).len(), 16);
        let case = Case::try_from(fields(declaration)).unwrap();
        let f = case.fields();
        assert!(!array(get(row, "argv")).is_empty(), "{}", f.name);
        assert!(!array(get(row, "texts")).is_empty(), "{}", f.name);
        if f.family == "join" && f.command != super::Command::Typecheck {
            assert!(!text(get(row, "module")).is_empty(), "{}", f.name);
        } else {
            assert_eq!(get(row, "module"), &Value::Null, "{}", f.name);
        }
    }

    let source = source();
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let active = |family| RUN_TABLE.contains(&family);
    let expected = rows.iter().filter(|row| active(identity(row).0));
    let actual = loaded.cases().iter().filter(|case| {
        let f = case.fields();
        active(f.family.as_str()) && ids.contains(&(f.family.as_str(), f.name.as_str()))
    });
    assert_eq!(expected.clone().count(), actual.clone().count());
    for (row, case) in expected.zip(actual) {
        let name = &case.fields().name;
        let declaration = get(row, "fields");
        assert_eq!(object(declaration).len(), 16, "{name}");
        let expected = fields(declaration);
        assert_eq!(case.fields(), &expected, "{name}");
        assert_eq!(
            case.fields().settings.entries(),
            expected.settings.entries(),
            "{name}"
        );
        let argv: Vec<OsString> = array(get(row, "argv"))
            .iter()
            .map(|v| text(v).into())
            .collect();
        assert_eq!(
            loaded
                .command(
                    case,
                    OsStr::new("quint"),
                    Path::new("/evidence"),
                    Some(9999)
                )
                .unwrap(),
            argv,
            "{name}"
        );
        let inputs: Vec<_> = DISPATCH
            .inputs(case, &source)
            .unwrap()
            .into_iter()
            .map(|(path, body)| (path, hexdigest(body.as_bytes())))
            .collect();
        assert_eq!(inputs, pairs(get(row, "texts")), "{name}");
    }
}

#[test]
fn each_declared_family_refuses_the_recorded_settings() {
    let rows = recorded_tests::rows(DOCUMENT, "refusals").unwrap();
    assert_eq!(rows.len(), 180);
    let source = source();
    let mut exercised = 0;
    for (index, row) in rows.iter().enumerate() {
        assert!(!rows[..index].contains(row), "duplicate refusal: {row:?}");
        let case = Case::try_from(fields(get(row, "case"))).unwrap();
        if DISPATCH
            .0
            .iter()
            .any(|(name, _)| *name == case.fields().family)
        {
            let refusal = DISPATCH.inputs(&case, &source).unwrap_err();
            assert_eq!(
                refusal.to_string(),
                text(get(row, "refusal")),
                "probe {index}"
            );
            exercised += 1;
        }
    }
    assert!(exercised > 0);
}
