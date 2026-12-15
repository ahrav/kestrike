use std::fs::{DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::replay::{self, REPLAY, replay};
use crate::fixtures::tests::script;
use crate::hit_gate::DIGEST;
use crate::json::{self, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_sources.json"))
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

/// The stand-ins that [`replayed`] writes: `cargo` names the replaying lister, whose replies stand
/// in the directory of `rust_log`, and `python` replays the Python child from the directory of
/// `python_log`. Each replaying script appends the digest of each input to its log.
pub(crate) struct Replayed {
    pub(crate) cargo: PathBuf,
    pub(crate) python: PathBuf,
    pub(crate) rust_log: PathBuf,
    pub(crate) python_log: PathBuf,
}

/// `replayed` writes the stand-ins of [`replay`] under `directory`, adds the recorded rows and
/// refusals of the lister beside the replaying lister, and writes [`REPLAY`] as `python/python3`
/// beside the recorded replies of the Python child. Each recorded key names a file, so `replayed`
/// checks the `rows` and `refused` keys of `replay::recorded` as SHA-256 digests before it calls
/// [`replay`], and the keys of `recorded` before it writes their replies. The replaying lister
/// returns rows when available, so `replayed` checks each digest from `recorded("rows")` or
/// `recorded("refused")` for a conflicting entry in the opposite category in either recording.
pub(crate) fn replayed(directory: &Path) -> Replayed {
    for member in ["rows", "refused"] {
        replies(replay::recorded(member), member);
    }
    let cargo = replay(directory);
    let rust = directory.join("rust");
    let python = directory.join("python");
    DirBuilder::new()
        .mode(0o700)
        .create(&python)
        .unwrap_or_else(|error| panic!("{}: {error}", python.display()));
    script(&python.join("python3"), REPLAY);
    for (member, folder, suffix) in [
        ("rows", &rust, ""),
        ("refused", &rust, ".refused"),
        ("declared", &python, ""),
    ] {
        for (digest, reply) in replies(recorded(member), member) {
            let other = match member {
                "rows" => Some("refused"),
                "refused" => Some("rows"),
                _ => None,
            };
            if let Some(other) = other {
                assert!(
                    !holds(replay::recorded(other), digest) && !holds(recorded(other), digest),
                    "the recordings hold {digest} under {member} and under {other}"
                );
            }
            let written = match member {
                "declared" => None,
                _ => match replay::recorded(member) {
                    Value::Object(gates) => gates.get_text(digest),
                    _ => None,
                },
            };
            match written {
                Some(Value::String(written)) => assert_eq!(
                    written, reply,
                    "the two recordings give one reply for {digest}"
                ),
                _ => added(&folder.join(format!("{digest}{suffix}")), reply.as_bytes()),
            }
        }
    }
    Replayed {
        cargo,
        python: python.join("python3"),
        rust_log: rust.join("listed.log"),
        python_log: python.join("listed.log"),
    }
}

fn holds(recorded: &Value, digest: &Text) -> bool {
    matches!(recorded, Value::Object(replies) if replies.get_text(digest).is_some())
}

fn replies<'a>(recorded: &'a Value, member: &str) -> Vec<(&'a Text, &'a Text)> {
    let Value::Object(replies) = recorded else {
        panic!("the recorded {member} are an object");
    };
    replies
        .iter()
        .map(|(digest, reply)| {
            assert!(
                DIGEST.fullmatch(digest),
                "the recorded {member} are keyed by SHA-256 digests, not {digest:?}"
            );
            let Value::String(reply) = reply else {
                panic!("a recorded reply is a text");
            };
            (digest, reply)
        })
        .collect()
}

fn added(path: &Path, bytes: &[u8]) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(bytes).expect("the reply is written");
}
