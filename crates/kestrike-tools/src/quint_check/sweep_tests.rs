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
const FROZEN_COMMIT: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";
const RUNNER_BLOB: &str = "8747df080ea10438b2836b802fe1524cc37038d0";
static BLOBS: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    recorded_tests::blobs(DOCUMENT)
        .unwrap()
        .into_iter()
        .collect()
});

pub(super) fn frozen_blob(path: &str) -> &'static str {
    &BLOBS[path]
}

const LIVE_WRITER_LEAVES: &[(&str, &str, &str)] = &[
    (
        "quint/binder_check.py",
        "d696f8cbec08219ce7174e199701851d3959440e",
        "08d539a2bc7956ad3e1081e8104bef0be07fcdbb",
    ),
    (
        "quint/detect_route_check.py",
        "8d0d38c2a54a18305209921b30ca67308790f417",
        "4571b4ef941722c12c9a1c50514ec695976b6dd0",
    ),
    (
        "quint/detect_witness_fixtures.py",
        "001ea763e15441107e6c1e4b1f620d97e8dcaee2",
        "a613c3304348b533af08cbedb88526e14965f080",
    ),
];

pub(super) fn live_blob<'a>(path: &str, expected: &'a str) -> Result<&'a str, String> {
    let Some(&(_, frozen, live)) = LIVE_WRITER_LEAVES.iter().find(|entry| entry.0 == path) else {
        return Ok(expected);
    };
    if expected != frozen {
        return Err(format!(
            "{path} recorded {expected}, expected frozen blob {frozen}"
        ));
    }
    Ok(live)
}

#[test]
fn a_live_writer_leaf_requires_its_frozen_recording_identity() {
    for &(path, frozen, live) in LIVE_WRITER_LEAVES {
        assert_eq!(frozen_blob(path), frozen);
        assert_eq!(live_blob(path, frozen), Ok(live));
        assert_eq!(
            live_blob(path, live),
            Err(format!(
                "{path} recorded {live}, expected frozen blob {frozen}"
            ))
        );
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
            Ok(bytes) => assert_eq!(
                blob_id::<sha1::Sha1>(&bytes),
                live_blob(path, expected).unwrap(),
                "{path}"
            ),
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
    assert_eq!(rows.len(), 1486);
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
