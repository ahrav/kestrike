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
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::{Text, newlines};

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
/// as `\n`.
pub(crate) fn read_repo(path: &str) -> String {
    fs::read_to_string(ROOT.join(path))
        .map(newlines)
        .unwrap_or_else(|error| panic!("{path}: {error}"))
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

pub(crate) fn entry(id: &str) -> &'static Value {
    entries()
        .into_iter()
        .find_map(|(name, entry)| (name == id).then_some(entry))
        .unwrap_or_else(|| panic!("no binding entry {id}"))
}

/// `transcription_files` returns the sorted, deduplicated checkout paths that `transcription_drift`
/// reads for `declared`: strength and kernel paths carry the `package` prefix, and production paths
/// are the declared values.
pub(crate) fn transcription_files(declared: &Value) -> Vec<String> {
    let package = string(member(declared, "package"));
    let mut files: Vec<String> = array(member(declared, "strengths"))
        .iter()
        .map(|strength| format!("{package}/{}", string(member(strength, "file"))))
        .collect();
    for binding in array(member(declared, "bindings")) {
        if let Some(site) = object(binding).get("production") {
            files.push(string(member(site, "file")).to_owned());
        }
        if let Some(site) = object(binding).get("kernel") {
            files.push(format!("{package}/{}", string(member(site, "file"))));
        }
    }
    files.sort_unstable();
    files.dedup();
    files
}

/// `Scratch::new` creates a mode-0700 directory under the scratch root and stores its canonical path.
/// `Drop` attempts recursive removal and ignores cleanup errors.
pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn new(label: &str) -> Self {
        let made = make_temp_dir(&format!("kestrike-tools-genmc-{label}-"), scratch_root())
            .expect("the scratch directory is made");
        match made.canonicalize() {
            Ok(canonical) => Self(canonical),
            Err(error) => {
                let _ = fs::remove_dir(&made);
                panic!("{}: {error}", made.display());
            }
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// `write` creates missing parent directories with mode 0700 and writes `bytes` to the file at
    /// `relative`; path normalization skips empty and `.` components of `relative`.
    pub(crate) fn write(&self, relative: &str, bytes: &[u8]) {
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
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `Checkout` copies each requested checkout file to the same relative path under the scratch root
/// and retains its original bytes for restoration.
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
                let bytes =
                    fs::read(ROOT.join(file)).unwrap_or_else(|error| panic!("{file}: {error}"));
                scratch.write(file, &bytes);
                (file.clone(), bytes)
            })
            .collect();
        Self { scratch, files }
    }

    pub(crate) fn root(&self) -> &Path {
        self.scratch.path()
    }

    /// `edited` writes `text` over the copy of `file`, calls `check` with the scratch root, and writes
    /// the retained original bytes of `file` back before it returns the value of `check`.
    pub(crate) fn edited<T>(&self, file: &str, text: &str, check: impl FnOnce(&Path) -> T) -> T {
        let (_, original) = self
            .files
            .iter()
            .find(|(copied, _)| copied == file)
            .unwrap_or_else(|| panic!("{file} is no file the scratch checkout copies"));
        self.scratch.write(file, text.as_bytes());
        let checked = check(self.root());
        self.scratch.write(file, original);
        checked
    }
}
