use std::fs::{self, DirBuilder, File};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::test_support::{artifact, shell_word};
use crate::fixtures::tests::script;
use crate::json::{self, Object, Value};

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
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

pub(crate) fn recorded(name: &str) -> &'static Value {
    RECORDED
        .get(name)
        .unwrap_or_else(|| panic!("the recorded document holds {name}"))
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|entry| entry.join(program).is_file()))
}

/// `replay` returns the path to a `cargo` stand-in that emits one `compiler-artifact` line with the
/// replaying lister's path in its `executable` field. `replay` writes that line to
/// `cargo/artifact.json` under `directory`, and the stand-in prints the file's first line with the
/// shell's own `read` and `printf`. The script names the file by its whole path as one shell word,
/// so a copy or a link of the script prints the same line.
///
/// # Panics
///
/// `replay` panics with the missing program's name if `on_path` returns false for `sha256sum` or `cat`.
pub(crate) fn replay(directory: &Path) -> PathBuf {
    for program in ["sha256sum", "cat"] {
        assert!(
            on_path(program),
            "the replaying lister needs `{program}` on PATH"
        );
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
    for (member, suffix) in [("rows", ""), ("refused", ".refused")] {
        let Value::Object(replies) = recorded(member) else {
            panic!("the recorded {member} are an object");
        };
        for (digest, reply) in replies.iter() {
            let Value::String(reply) = reply else {
                panic!("a recorded reply is a text");
            };
            let name = format!("{digest}{suffix}");
            fs::write(rows.join(name), reply.as_bytes()).expect("the reply is written");
        }
    }
    let cargo = tools.join("cargo");
    let record = tools.join("artifact.json");
    File::create_new(&record)
        .and_then(|mut file| writeln!(file, "{}", artifact(&lister)))
        .unwrap_or_else(|error| panic!("{}: {error}", record.display()));
    script(
        &cargo,
        &format!(
            "#!/bin/sh\nIFS= read -r record < {} || exit 2\nprintf '%s\\n' \"$record\"\n",
            shell_word(&record)
        ),
    );
    cargo
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
