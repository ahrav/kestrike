//! Frozen cases supplement the family recordings at the run table boundary.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CString, OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::case_tests::{array, fields, object, pairs, text};
use super::{Case, DISPATCH, RUN_TABLE, names_tests, recorded_tests};
use crate::json::{self, Value};
use crate::ownership::{Opened, PathError, open_regular};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("sweep_recorded.json");
const FROZEN_COMMIT: &str = "89124748728a9a149164b043544583082d89f2f3";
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

pub(super) fn source_blob(top: &Path, path: &str) -> Result<String, String> {
    read_blob(top, path, |path| {
        path.ends_with(".py")
            .then(|| BLOBS.get(path).cloned())
            .flatten()
    })
}

/// `read_blob` hashes bytes from the same `O_NONBLOCK` descriptor that `open_regular` verified as regular, and rejects FIFOs, directories, sockets and devices before reading. When `open_regular` returns `Opened::Absent` and `fs::metadata` then reports `NotFound`, or when the open itself fails with `NotFound`, `read_blob` returns the value supplied by `missing(path)` or, for `None`, that error prefixed with `{path}: `.
pub(super) fn read_blob(
    top: &Path,
    path: &str,
    missing: impl FnOnce(&str) -> Option<String>,
) -> Result<String, String> {
    let full = top.join(path);
    blob_of(&full, path, open_regular(&full), missing)
}

fn blob_of(
    full: &Path,
    path: &str,
    opened: Result<Opened, PathError>,
    missing: impl FnOnce(&str) -> Option<String>,
) -> Result<String, String> {
    let absent = |error: &io::Error| match error.kind() {
        io::ErrorKind::NotFound => missing(path).ok_or_else(|| format!("{path}: {error}")),
        _ => Err(format!("{path}: {error}")),
    };
    let file = match opened {
        Ok(Opened::File(file)) => file,
        Ok(Opened::Other) => return Err(format!("{path}: not a regular file")),
        Ok(Opened::Absent) => {
            return match fs::metadata(full) {
                Err(error) => absent(&error),
                Ok(_) => Err(format!("{path}: absent")),
            };
        }
        Err(error) => return absent(error.error()),
    };
    let mut bytes = Vec::new();
    (&file)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{path}: {error}"))?;
    Ok(blob_id::<sha1::Sha1>(&bytes))
}

#[test]
fn a_source_that_is_a_fifo_fails_before_its_read() {
    let scratch = Scratch::new("source-blob-fifo");
    fs::write(scratch.0.join("model.qnt"), b"module m {}\n").unwrap();
    assert_eq!(
        source_blob(&scratch.0, "model.qnt"),
        Ok(blob_id::<sha1::Sha1>(b"module m {}\n"))
    );
    let recorded = |_: &str| Some("recorded".to_owned());
    assert_eq!(
        read_blob(&scratch.0, "missing.qnt", recorded),
        Ok("recorded".into())
    );
    let fifo = CString::new(scratch.0.join("fifo.qnt").as_os_str().as_bytes()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call, which keeps no pointer.
    let made = unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", io::Error::last_os_error());
    assert_eq!(
        source_blob(&scratch.0, "fifo.qnt"),
        Err("fifo.qnt: not a regular file".into())
    );
    assert_eq!(
        read_blob(&scratch.0, "fifo.qnt", recorded),
        Err("fifo.qnt: not a regular file".into())
    );
}

#[test]
fn the_recorded_blob_stands_for_a_script_the_tree_does_not_hold_alone() {
    let scratch = Scratch::new("source-blob-fallback");
    fs::write(scratch.0.join("model.qnt"), b"module m {}\n").unwrap();
    let recorded = |_: &str| Some("recorded".to_owned());
    // `blob_of` uses the recorded blob if a regular file disappears between the status read and the open, or if the metadata recheck returns `NotFound`.
    let gone = scratch.0.join("gone.py");
    let opened = Err(PathError::new(&gone, io::ErrorKind::NotFound.into()));
    assert_eq!(
        blob_of(&gone, "gone.py", opened, recorded),
        Ok("recorded".into())
    );
    assert_eq!(
        blob_of(
            &scratch.0.join("model.qnt"),
            "model.qnt",
            Ok(Opened::Absent),
            recorded
        ),
        Err("model.qnt: absent".into())
    );
    // `read_blob` propagates `ENOTDIR` when a regular file appears as a parent path component.
    let below = io::Error::from_raw_os_error(libc::ENOTDIR);
    assert_eq!(
        read_blob(&scratch.0, "model.qnt/inner.py", recorded),
        Err(format!("model.qnt/inner.py: {below}"))
    );
    // `source_blob` consults `BLOBS` only for missing paths ending in `.py`.
    assert!(BLOBS.contains_key("quint/put.qnt"));
    let missing = io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        source_blob(&scratch.0, "quint/put.qnt"),
        Err(format!("quint/put.qnt: {missing}"))
    );
}

#[test]
fn a_blob_of_more_than_a_mebibyte_is_hashed_whole() {
    let scratch = Scratch::new("source-blob-long");
    let long = vec![b'm'; (1 << 20) + 1];
    fs::write(scratch.0.join("long.qnt"), &long).unwrap();
    assert_eq!(
        source_blob(&scratch.0, "long.qnt"),
        Ok(blob_id::<sha1::Sha1>(&long))
    );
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
