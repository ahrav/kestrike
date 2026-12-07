//! The caller supplies a fresh top for each tree. File triples distinguish a link's target from a regular file's contents.

use std::fs::{DirBuilder, File, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::json::{self, Value};
use crate::text::Text;

pub(super) static RECORD: LazyLock<Value> =
    LazyLock::new(|| json::parse_unique(include_str!("recorded.json")).unwrap());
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

pub(crate) fn write_tree(top: &Path, files: &Value) {
    for entry in list(files) {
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
        let dest = top.join(name);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dest.parent().unwrap())
            .unwrap();
        let data = string(data);
        match string(kind) {
            "dir" => DirBuilder::new().mode(0o700).create(dest).unwrap(),
            "link" => symlink(data, dest).unwrap(),
            kind => {
                let mut file = File::create_new(dest).unwrap();
                match kind {
                    "closed" | "text" => file.write_all(data.as_bytes()).unwrap(),
                    "hex" => {
                        let (pairs, remainder) = data.as_bytes().as_chunks::<2>();
                        assert!(remainder.is_empty());
                        for pair in pairs {
                            file.write_all(&[u8::from_str_radix(
                                std::str::from_utf8(pair).unwrap(),
                                16,
                            )
                            .unwrap()])
                                .unwrap();
                        }
                    }
                    _ => panic!("unknown file kind {kind}"),
                }
                if kind == "closed" {
                    file.set_permissions(Permissions::from_mode(0o000)).unwrap();
                }
            }
        }
    }
}
