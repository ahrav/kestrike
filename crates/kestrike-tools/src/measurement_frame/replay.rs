//! The stand-in lister appends the digest of each input to `listed.log` in the directory of its
//! replies. It writes a recorded refusal to standard error and exits 2, and for an input with no
//! recorded reply it writes `replay: no rows for <digest>` to standard error and exits 2.

use std::fs::{DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::test_support::{artifact, printed};
use crate::fixtures::tests::script;
use crate::hit_gate::DIGEST;
use crate::json::{self, Object, Value};
use crate::text::Text;

/// The stand-in looks up replies by the hexadecimal SHA-256 digest of its standard input, in the
/// directory of the copy that `$0` names.
pub(crate) const REPLAY: &str = r#"#!/bin/sh
rows=${0%/*}
sum=$(sha256sum) || exit 2
sum=${sum%% *}
echo "$sum" >> "$rows/listed.log"
if [ -f "$rows/$sum" ]; then
  exec cat -- "$rows/$sum"
fi
if [ -f "$rows/$sum.refused" ]; then
  cat -- "$rows/$sum.refused" >&2
  exit 2
fi
echo "replay: no rows for $sum" >&2
exit 2
"#;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_gates.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => {
            named_once(&document);
            document
        }
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

/// `named_once` panics if two rows of `manifest_roots` or two cases of `parent_gates` in
/// `document` have the same name, or if one of them has no text as its name.
fn named_once(document: &Object) {
    for member in ["manifest_roots", "parent_gates"] {
        let Some(Value::Array(rows)) = document.get(member) else {
            panic!("the recorded {member} are an array");
        };
        let mut names = std::collections::BTreeSet::new();
        for row in rows {
            let name = match row {
                Value::Array(row) => row.first(),
                Value::Object(case) => case.get("name"),
                _ => None,
            };
            let Some(Value::String(name)) = name else {
                panic!("a row of the recorded {member} is named, not {row:?}");
            };
            assert!(
                names.insert(name),
                "the recorded {member} hold two rows named {name:?}"
            );
        }
    }
}

pub(crate) fn recorded(name: &str) -> &'static Value {
    RECORDED
        .get(name)
        .unwrap_or_else(|| panic!("the recorded document holds {name}"))
}

/// `manifest` returns the text and roots from the first `manifest_roots` row whose name matches
/// `name`. The roots are the four recorded members, or the one member `raises` with the class of
/// the exception recorded for that text.
///
/// # Panics
///
/// `manifest` panics if a row encountered during lookup has a shape other than
/// `[string, string, object]` or if no row has the name.
pub(crate) fn manifest(name: &str) -> (&'static Text, &'static Object) {
    let Value::Array(rows) = recorded("manifest_roots") else {
        panic!("the recorded manifests are an array");
    };
    for row in rows {
        let Value::Array(row) = row else {
            panic!("a recorded manifest is an array");
        };
        let [
            Value::String(given),
            Value::String(text),
            Value::Object(roots),
        ] = &row[..]
        else {
            panic!("a recorded manifest is a name, a text and its roots");
        };
        if *given == name {
            return (text, roots);
        }
    }
    panic!("the recorded manifests hold {name}");
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|entry| entry.join(program).is_file()))
}

/// `replay` returns the path to a `cargo` stand-in that emits one `compiler-artifact` line with the
/// replaying lister's path in its `executable` field. The script holds the line as one shell word
/// and prints it with the shell's own `printf`, so a copy or a link of the script prints the same
/// line.
///
/// # Panics
///
/// `replay` panics with the missing program's name if `on_path` returns false for `sha256sum` or `cat`.
pub(crate) fn replay(directory: &Path) -> PathBuf {
    replayed(directory, &RECORDED)
}

/// `replayed` is [`replay`] with the members `rows` and `refused` of `document` as the lister's
/// replies. `replayed` creates a new file for each reply: `<digest>` for `rows` and
/// `<digest>.refused` for `refused`.
///
/// # Panics
///
/// `replayed` panics before creating directories if a key in either member is not exactly 64
/// lowercase hexadecimal digits, a reply is not a string or one digest is a key in both members.
fn replayed(directory: &Path, document: &Object) -> PathBuf {
    for program in ["sha256sum", "cat"] {
        assert!(
            on_path(program),
            "the replaying lister needs `{program}` on PATH"
        );
    }
    let mut replies = Vec::new();
    let mut digests = std::collections::BTreeSet::new();
    for (member, suffix) in [("rows", ""), ("refused", ".refused")] {
        let Some(Value::Object(recorded)) = document.get(member) else {
            panic!("the recorded {member} are an object");
        };
        for (digest, reply) in recorded.iter() {
            assert!(
                DIGEST.fullmatch(digest),
                "the recorded {member} are keyed by SHA-256 digests, not {digest:?}"
            );
            assert!(
                digests.insert(digest),
                "the recorded rows and the recorded refused both hold {digest:?}"
            );
            let Value::String(reply) = reply else {
                panic!("a recorded reply is a text");
            };
            replies.push((format!("{digest}{suffix}"), reply));
        }
    }
    let made = |name: &str| {
        let made = directory.join(name);
        DirBuilder::new()
            .mode(0o700)
            .create(&made)
            .unwrap_or_else(|error| panic!("{}: {error}", made.display()));
        made
    };
    let (tools, rows) = (made("cargo"), made("rust"));
    let lister = rows.join("replay");
    script(&lister, REPLAY);
    for (name, reply) in replies {
        let path = rows.join(name);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        file.write_all(reply.as_bytes())
            .expect("the reply is written");
    }
    let cargo = tools.join("cargo");
    script(
        &cargo,
        &format!("#!/bin/sh\n{}\n", printed(&artifact(&lister))),
    );
    cargo
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
