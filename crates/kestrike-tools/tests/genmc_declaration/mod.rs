#![cfg(target_os = "linux")]
//! Cases that hold the committed GenMC declaration, `verification/genmc/expected.json`, to the kernel
//! package it names, the RC11 litmus tests, the obligation catalog and the production sources of the
//! checkout this executable was built from. The checkout is read-only to every case; a case that checks
//! an edited source writes the edit into a scratch checkout of its own.

mod check_lines;
mod correspondence;
mod mutants;
mod text;
mod transcription;

use std::fs::{self, DirBuilder};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use kestrike_tools::genmc::read_text;
use kestrike_tools::genmc::transcription::transcription_drift;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::paths::confined;
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;

use crate::scratch_support::scratch_root;

pub(crate) const DECLARATION: &str = "verification/genmc/expected.json";

pub(crate) static ROOT: LazyLock<PathBuf> = LazyLock::new(|| {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
});

pub(crate) static EXPECTED: LazyLock<Value> = LazyLock::new(|| parsed(DECLARATION));

/// `read_repo` decodes the file at `path` under the checkout as UTF-8 and reads `\r\n` and a lone `\r`
/// as `\n`; empty and `.` components of `path`, a trailing `/` among them, name nothing.
pub(crate) fn read_repo(path: &str) -> String {
    read_text(&ROOT.join(Path::new(path).components().collect::<PathBuf>()))
        .unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// `joined` resolves a relative `file` against `package` and takes an absolute `file` as it stands,
/// dropping empty and `.` components, as the judge joins a kernel or strength file to the package.
pub(crate) fn joined(package: &str, file: &str) -> String {
    let path: PathBuf = Path::new(package)
        .join(file)
        .components()
        .filter(|component| *component != Component::CurDir)
        .collect();
    path.to_str().expect("a path of UTF-8").to_owned()
}

pub(crate) fn parsed(path: &str) -> Value {
    json::parse(&read_repo(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

pub(crate) fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

pub(crate) fn object_mut(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

pub(crate) fn member_mut<'v>(value: &'v mut Value, key: &str) -> &'v mut Value {
    object_mut(value)
        .get_mut(key)
        .unwrap_or_else(|| panic!("no member {key}"))
}

pub(crate) fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    object(value)
        .get(key)
        .unwrap_or_else(|| panic!("no member {key} in {value:?}"))
}

pub(crate) fn has(value: &Value, key: &str) -> bool {
    object(value).get(key).is_some()
}

pub(crate) fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

pub(crate) fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a text of UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
}

pub(crate) fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

pub(crate) fn texts(values: &[&str]) -> Value {
    Value::Array(values.iter().map(|value| text(value)).collect())
}

pub(crate) fn members(value: &Value) -> Vec<(&str, &Value)> {
    object(value)
        .iter()
        .map(|(key, value)| (key.to_str().expect("a key of UTF-8"), value))
        .collect()
}

pub(crate) fn package() -> &'static str {
    string(member(&EXPECTED, "package"))
}

pub(crate) fn entries() -> Vec<(&'static str, &'static Value)> {
    array(member(&EXPECTED, "bindings"))
        .iter()
        .map(|entry| (string(member(entry, "id")), entry))
        .collect()
}

/// `entry` is the last binding entry named `id`, the one a map keyed by id keeps.
pub(crate) fn entry(id: &str) -> &'static Value {
    entries()
        .into_iter()
        .rev()
        .find_map(|(name, entry)| (name == id).then_some(entry))
        .unwrap_or_else(|| panic!("no binding entry {id}"))
}

/// `transcription_files` returns the sorted, deduplicated checkout paths that `transcription_drift`
/// reads for `declared`: strength and kernel paths are [`joined`] to the `package`, production paths
/// are the declared values, and a side that is missing or null names no file.
pub(crate) fn transcription_files(declared: &Value) -> Vec<String> {
    let package = string(member(declared, "package"));
    let mut files: Vec<String> = array(member(declared, "strengths"))
        .iter()
        .map(|strength| joined(package, string(member(strength, "file"))))
        .collect();
    fn site<'v>(binding: &'v Value, side: &str) -> Option<&'v Value> {
        object(binding)
            .get(side)
            .filter(|site| !matches!(site, Value::Null))
    }
    for binding in array(member(declared, "bindings")) {
        if let Some(site) = site(binding, "production") {
            files.push(string(member(site, "file")).to_owned());
        }
        if let Some(site) = site(binding, "kernel") {
            files.push(joined(package, string(member(site, "file"))));
        }
    }
    files.sort_unstable();
    files.dedup();
    files
}

/// `Scratch::new` creates a directory under the canonical scratch root, which makes the stored path
/// canonical, and then sets its mode to 0700 with `fchmodat` and `AT_SYMLINK_NOFOLLOW`, restoring owner
/// bits the umask cleared. `Drop` removes the directory recursively and panics on a failed removal
/// unless the thread is already panicking.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new(label: &str) -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        let path = make_temp_dir(&format!("kestrike-tools-genmc-{label}-"), &root)
            .expect("the scratch directory is made");
        let name = std::ffi::CString::new(path.as_os_str().as_bytes())
            .expect("the scratch path holds no NUL byte");
        // SAFETY: `name` keeps the NUL-terminated pathname valid until `fchmodat` returns.
        let changed = unsafe {
            libc::fchmodat(
                libc::AT_FDCWD,
                name.as_ptr(),
                0o700,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        assert_eq!(
            changed,
            0,
            "{}: {}",
            path.display(),
            std::io::Error::last_os_error()
        );
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// `write` creates missing parent directories with mode 0700 and writes `bytes` to the file at
    /// `relative`; path normalization skips empty and `.` components of `relative`. `write` panics
    /// before creating directories or writing bytes if `relative` is absolute or contains `..`.
    pub(crate) fn write(&self, relative: &str, bytes: &[u8]) {
        let inside = Path::new(relative)
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir));
        assert!(
            inside,
            "{relative} names a file outside the scratch directory"
        );
        let path: PathBuf = self.0.join(relative).components().collect();
        let parent = path.parent().expect("a file has a directory");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .unwrap_or_else(|error| panic!("{}: {error}", parent.display()));
        fs::write(&path, bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            removed.unwrap_or_else(|error| panic!("{}: {error}", self.0.display()));
        }
    }
}

/// `Checkout` copies each requested checkout file to the same relative path under its own scratch
/// directory and retains its original bytes for restoration. `Checkout` reads a source only when
/// [`confined`] places it under the checkout.
pub(crate) struct Checkout {
    scratch: Scratch,
    files: Vec<(String, Vec<u8>)>,
}

impl Checkout {
    pub(crate) fn new(label: &str, files: &[String]) -> Self {
        let scratch = Scratch::new(label);
        let files: Vec<(String, Vec<u8>)> = files
            .iter()
            .map(|file| {
                let source = confined(&ROOT, Path::new(file))
                    .unwrap_or_else(|refusal| panic!("{file}: {refusal}"));
                let bytes = fs::read(source).unwrap_or_else(|error| panic!("{file}: {error}"));
                scratch.write(file, &bytes);
                (file.clone(), bytes)
            })
            .collect();
        Self { scratch, files }
    }

    /// `drift` writes `text` over the copy of `file`, reads the drift of the declaration under the
    /// scratch directory, and writes the retained original bytes of `file` back before it returns the
    /// drift or panics on a failed read.
    pub(crate) fn drift(&self, file: &str, text: &str) -> Vec<String> {
        let (_, original) = self
            .files
            .iter()
            .find(|(copied, _)| copied == file)
            .unwrap_or_else(|| panic!("{file} is no file the scratch checkout copies"));
        self.scratch.write(file, text.as_bytes());
        let drift = transcription_drift(&EXPECTED, self.scratch.path());
        self.scratch.write(file, original);
        drift.expect("the sources read")
    }
}
