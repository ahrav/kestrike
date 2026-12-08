//! The caller supplies a fresh top for each tree. File triples distinguish a link's target from a regular file's contents.

use std::fs::{DirBuilder, File, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use crate::json::{self, Value};
use crate::text::Text;

pub(super) fn record() -> Value {
    let record = json::parse_unique(include_str!("recorded.json")).unwrap();
    let meta = member(&record, "recorded");
    for (key, path) in [
        ("blob", "scripts/classify-atomics.py"),
        ("helper_blob", "scripts/judge-rc11.py"),
    ] {
        let bytes = std::fs::read(top().join(path)).unwrap();
        assert_eq!(
            crate::red_green::tree::blob_id::<sha1::Sha1>(&bytes),
            string(member(meta, key)),
            "{path}"
        );
    }
    record
}
pub(super) fn member<'a>(row: &'a Value, key: &str) -> &'a Value {
    let Value::Object(row) = row else {
        panic!("expected a record: {row:?}")
    };
    row.get(key).unwrap_or_else(|| panic!("missing {key}"))
}
pub(super) fn list(v: &Value) -> &[Value] {
    let Value::Array(a) = v else {
        panic!("expected a list: {v:?}")
    };
    a
}
pub(super) fn string(v: &Value) -> &str {
    let Value::String(s) = v else {
        panic!("expected text: {v:?}")
    };
    s.to_str().unwrap()
}
pub(super) fn val(s: &str) -> Value {
    Value::String(Text::from(s))
}
pub(super) fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub(super) fn long_name() -> String {
    "A".repeat(1 << 20)
}

enum Entry<'a> {
    Directory,
    ClosedDirectory,
    Link(&'a str),
    File(Vec<u8>, bool),
}

/// Each triple names a `dir`, `closed-dir`, `link`, `text`, `closed`, `hex` or `long-struct` entry.
/// The caller owns a stable private top and removes mode-zero directories before cleaning the tree.
/// The result selects the readable arm for a mode-zero file named `denied` at the top.
pub(crate) fn write_tree(top: &Path, files: &Value) -> bool {
    let mut denied_readable = false;
    let entries: Vec<_> = list(files)
        .iter()
        .map(|entry| {
            let [name, kind, data] = list(entry) else {
                panic!("expected a file triple")
            };
            let Value::String(name) = name else {
                panic!("expected a filename")
            };
            let os = name.to_os().unwrap();
            let name = Path::new(&os);
            assert!(
                name.components()
                    .all(|p| matches!(p, std::path::Component::Normal(_)))
            );
            let data = string(data);
            let entry = match string(kind) {
                "dir" => Entry::Directory,
                "closed-dir" => Entry::ClosedDirectory,
                "link" => Entry::Link(data),
                "text" => Entry::File(data.as_bytes().to_vec(), false),
                "closed" => Entry::File(data.as_bytes().to_vec(), true),
                "long-struct" => {
                    assert_eq!(data.matches("<NAME>").count(), 1);
                    Entry::File(data.replacen("<NAME>", &long_name(), 1).into_bytes(), false)
                }
                "hex" => {
                    let (pairs, remainder) = data.as_bytes().as_chunks::<2>();
                    assert!(remainder.is_empty());
                    Entry::File(
                        pairs
                            .iter()
                            .map(|pair| {
                                u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap()
                            })
                            .collect(),
                        false,
                    )
                }
                kind => panic!("unknown file kind {kind}"),
            };
            (name.to_path_buf(), entry)
        })
        .collect();
    for (name, entry) in entries {
        let mut parent = top.to_path_buf();
        for part in name.parent().unwrap().components() {
            parent.push(part);
            if let Err(e) = DirBuilder::new().mode(0o700).create(&parent) {
                assert!(
                    e.kind() == std::io::ErrorKind::AlreadyExists
                        && parent.symlink_metadata().unwrap().is_dir(),
                    "{}: {e}",
                    parent.display()
                );
            }
        }
        let dest = top.join(&name);
        match entry {
            Entry::Directory => DirBuilder::new().mode(0o700).create(dest).unwrap(),
            Entry::ClosedDirectory => DirBuilder::new().mode(0o000).create(dest).unwrap(),
            Entry::Link(data) => symlink(data, dest).unwrap(),
            Entry::File(data, closed) => {
                let mut file = File::create_new(&dest).unwrap();
                file.write_all(&data).unwrap();
                if closed {
                    file.set_permissions(Permissions::from_mode(0o000)).unwrap();
                    if name == Path::new("denied") {
                        denied_readable = File::open(dest).is_ok();
                    }
                }
            }
        }
    }
    denied_readable
}
