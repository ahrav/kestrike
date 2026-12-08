//! The identity records the executable spelling from Cargo. Its SHA-256 covers the bytes read
//! through one descriptor, opened with that spelling after the revision query.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::{End, Refusal, artifact::selected, git_revision};
use crate::environ::{self, Environ};
use crate::json::{Object, Value};
use crate::text::{Text, text};
use crate::{fixtures, guest_binder};

/// Reads the file using `path` as spelled, including a final slash.
///
/// # Errors
///
/// An open, read or close error refuses the digest even if all bytes were read.
pub fn sha256_of(path: &Path) -> Result<String, Refusal> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(Refusal::new("embedded null byte"));
    }
    digested(path, &Text::from_os(path.as_os_str()), fixtures::close)
}

pub(super) fn digested(
    path: &Path,
    name: &Text,
    close: impl FnOnce(File) -> std::io::Result<()>,
) -> Result<String, Refusal> {
    let unreadable = |e: std::io::Error| {
        Refusal::new(text!("unreadable executable ", name, ": ", e.to_string()))
    };
    let mut file = File::open(path).map_err(unreadable)?;
    let digest = guest_binder::sha256(&mut file);
    close(file).map_err(unreadable)?;
    digest.map_err(unreadable)
}

fn profile_env(environ: &Environ) -> Value {
    let mut sorted = BTreeMap::new();
    for (key, value) in environ {
        if key.as_bytes().starts_with(b"CARGO_PROFILE_") {
            sorted.entry(Text::from_os(key)).or_insert(value);
        }
    }
    let mut profile = Object::new();
    for (key, value) in sorted {
        profile.insert(key, Value::String(Text::from_os(value)));
    }
    Value::Object(profile)
}

/// The caller supplies trusted paths and environment. Relative executables resolve from the working
/// directory. The caller must meet [`git_revision`]'s preconditions during the query on `top`.
///
/// # Errors
///
/// Selection errors propagate. `identity` rejects an unset or empty `CARGO_PROFILE_DEV_LTO`, then
/// an empty feature list. A Git query error refuses before hashing. A completed query with no revision
/// gives the executable's open, read or close error precedence over the missing revision.
pub fn identity(
    lines: &[&str],
    features: &OsStr,
    pins: &[Text],
    top: &Path,
    environ: &Environ,
) -> Result<Value, End> {
    let mut artifact = selected(lines)?;
    let lto = environ::get(environ, "CARGO_PROFILE_DEV_LTO")
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            Refusal::new("the build pins no LTO setting: CARGO_PROFILE_DEV_LTO is unset")
        })?;
    let features: Vec<_> = features
        .as_bytes()
        .split(|&b| b == b',')
        .filter(|f| !f.is_empty())
        .map(|f| Value::String(Text::from_os(OsStr::from_bytes(f))))
        .collect();
    if features.is_empty() {
        return Err(Refusal::new("the compiler reported no target features").into());
    }
    let revision = git_revision(top, environ)?;
    let Some(Value::String(name)) = artifact.message.remove("executable") else {
        unreachable!("selection admitted a path string")
    };
    let path = name.to_os().expect("selection encoded all path components");
    let digest = digested(Path::new(&path), &name, fixtures::close)?;
    let revision = revision.ok_or_else(|| Refusal::new("git names no checked-out revision"))?;
    let variable =
        |key| environ::get(environ, key).map_or(Value::Null, |v| Value::String(Text::from_os(v)));
    let mut ci = Object::new();
    for key in ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"] {
        ci.insert(key, variable(key));
    }
    let mut record = Object::new();
    record.insert("revision", Value::String(revision.into()));
    record.insert("ci", Value::Object(ci));
    record.insert("executable", Value::String(name));
    record.insert("sha256", Value::String(digest.into()));
    record.insert("profile", Value::String("test".into()));
    record.insert(
        "cargo_profile",
        artifact
            .message
            .remove("profile")
            .expect("selected test profile"),
    );
    record.insert("lto", Value::String(Text::from_os(lto)));
    record.insert("profile_env", profile_env(environ));
    record.insert("rustflags", variable("RUSTFLAGS"));
    record.insert("target_features", Value::Array(features));
    record.insert(
        "native_build",
        Value::Array(pins.iter().cloned().map(Value::String).collect()),
    );
    Ok(Value::Object(record))
}
