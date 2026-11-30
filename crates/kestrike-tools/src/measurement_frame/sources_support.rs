use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::replay::{REPLAY, replay};
use crate::fixtures::tests::script;
use crate::json::{self, Object, Value};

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
/// beside the recorded replies of the Python child.
pub(crate) fn replayed(directory: &Path) -> Replayed {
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
        let Value::Object(replies) = recorded(member) else {
            panic!("the recorded {member} are an object");
        };
        for (digest, reply) in replies.iter() {
            let Value::String(reply) = reply else {
                panic!("a recorded reply is a text");
            };
            assert!(
                digest.len() == 64
                    && digest
                        .as_bytes()
                        .iter()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
                "the recorded {member} are keyed by SHA-256 digests, not {digest:?}"
            );
            added(&folder.join(format!("{digest}{suffix}")), reply.as_bytes());
        }
    }
    Replayed {
        cargo,
        python: python.join("python3"),
        rust_log: rust.join("listed.log"),
        python_log: python.join("listed.log"),
    }
}

/// `added` creates `path` with `bytes`; where [`replay`] already wrote a reply of that digest, the
/// reply it wrote holds the same bytes.
fn added(path: &Path, bytes: &[u8]) {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => file.write_all(bytes).expect("the reply is written"),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            let held = fs::read(path).expect("the reply written beside is read");
            assert_eq!(held, bytes, "{} holds the recorded reply", path.display());
        }
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// `reaped` returns `true` when the `/proc/{pid}` lookup yields `NotFound`, including for a PID that
/// never identified a process.
pub(crate) fn reaped(pid: u32) -> bool {
    match fs::symlink_metadata(format!("/proc/{pid}")) {
        Ok(_) => false,
        Err(error) if error.kind() == ErrorKind::NotFound => true,
        Err(error) => panic!("/proc/{pid}: {error}"),
    }
}
