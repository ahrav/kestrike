//! A census trusts its caller's source tree. Each spelling identifies one reading for the store's lifetime.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::json::Value;
use crate::paths::pure_bytes;
use crate::production_text::{Analysis, analyzed};
use crate::python;
use crate::text::{Text, newlines, words};

use super::spans::{Span, enclosing_fns};

/// A terminal census error. Any refusals delivered before the error remain in the sink.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// An array or object cannot enter the set of requested paths.
    UnhashablePath,
    /// A surrogate in a source name has no filesystem byte representation.
    PathEncoding,
    PathNul,
    /// The source file contains invalid UTF-8.
    SourceEncoding,
    /// Span lookup requires a readable source, including for an empty span list.
    MissingSpanSource,
    /// The requested list of paths contains a non-text glob entry.
    GlobEntry,
    AbsoluteGlob,
    GlobPattern,
    GlobIo {
        path: PathBuf,
        kind: io::ErrorKind,
        errno: Option<i32>,
    },
    /// The diagnostic contains the whole glob entry and the component limit.
    GlobDepth(Text),
    WordEntry,
}

/// Newline-normalized UTF-8 source and its byte-aligned production and scanned views.
pub struct Source {
    pub original: String,
    pub analysis: Analysis,
    spans: OnceCell<Vec<Span>>,
}

impl Source {
    pub fn spans(&self) -> &[Span] {
        self.spans
            .get_or_init(|| enclosing_fns(self.analysis.scanned()))
    }
}

/// One census over caller-trusted paths, including absolute paths, links and paths outside the top.
/// A source read continues to EOF.
pub struct Store {
    pub(super) top: PathBuf,
    files: HashMap<Text, Result<Option<Source>, End>>,
    other: HashMap<String, Vec<Value>>,
    pub(super) globs: HashMap<Vec<Text>, Arc<[Text]>>,
}

/// Production text includes comments and literals; scanned text blanks their bytes.
#[derive(Clone, Copy)]
pub enum View {
    Production,
    Scanned,
}

pub fn flat(text: &str) -> String {
    words(text).collect::<Vec<_>>().join(" ")
}

fn read(top: &Path, name: &Text) -> Result<Option<Source>, End> {
    let os = name.to_os().ok_or(End::PathEncoding)?;
    if os.as_bytes().contains(&0) {
        return Err(End::PathNul);
    }
    let path = pure_bytes(os.as_bytes());
    #[cfg(test)]
    super::store_tests::OPENS.set(super::store_tests::OPENS.get() + 1);
    let Ok(file) = File::open(top.join(OsStr::from_bytes(&path))) else {
        return Ok(None);
    };
    #[cfg(test)]
    use super::store_tests::close_source;
    #[cfg(not(test))]
    use crate::fixtures::close as close_source;
    read_source(file, close_source)
}

pub(super) fn read_source(
    mut file: File,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<Option<Source>, End> {
    let mut bytes = Vec::new();
    let read = file.read_to_end(&mut bytes);
    if close(file).is_err() || read.is_err() {
        return Ok(None);
    }
    let original = newlines(String::from_utf8(bytes).map_err(|_| End::SourceEncoding)?);
    Ok(Some(Source {
        analysis: analyzed(&original),
        original,
        spans: OnceCell::new(),
    }))
}

impl Store {
    pub fn new(top: &Path) -> Self {
        Self {
            top: top.into(),
            files: HashMap::new(),
            other: HashMap::new(),
            globs: HashMap::new(),
        }
    }

    /// Set members have no defined order. Text paths retain their original spellings.
    pub fn seen(&self) -> impl Iterator<Item = Value> + '_ {
        self.files
            .keys()
            .cloned()
            .map(Value::String)
            .chain(self.other.values().flatten().cloned())
    }

    /// The first reading of a spelling, including an unreadable file, lasts for this census.
    pub fn load(&mut self, path: &Value) -> Result<Option<&Source>, End> {
        match path {
            Value::String(name) => {
                if !self.files.contains_key(name) {
                    self.files.insert(name.clone(), read(&self.top, name));
                }
                self.files[name]
                    .as_ref()
                    .map(Option::as_ref)
                    .map_err(Clone::clone)
            }
            Value::Object(_) | Value::Array(_) => Err(End::UnhashablePath),
            _ => {
                let key = match path {
                    Value::Bool(_) => python::int(path)
                        .expect("a boolean is integral")
                        .to_string(),
                    Value::Float(f) if f.fract() == 0.0 => python::int(path)
                        .expect("a whole float is integral")
                        .to_string(),
                    _ => python::repr(path),
                };
                let values = self.other.entry(key).or_default();
                if !values.iter().any(|v| python::same(v, path)) {
                    values.push(path.clone());
                }
                Ok(None)
            }
        }
    }

    pub fn text(&mut self, path: &Value) -> Result<Option<&str>, End> {
        Ok(self.load(path)?.map(|s| s.analysis.production()))
    }
    pub fn code(&mut self, path: &Value) -> Result<Option<&str>, End> {
        Ok(self.load(path)?.map(|s| s.analysis.scanned()))
    }
    pub fn scanned(&mut self, path: &Value) -> Result<&str, End> {
        Ok(self.code(path)?.unwrap_or(""))
    }
    pub fn spans(&mut self, path: &Value) -> Result<&[Span], End> {
        let source = self.load(path)?.ok_or(End::MissingSpanSource)?;
        Ok(source.spans())
    }
    /// Tests a nonblank needle after folding whitespace in both texts. Scanned text masks literals and comments.
    pub fn holds(&mut self, path: &Value, needle: &Value, view: View) -> Result<bool, End> {
        let source = match view {
            View::Production => self.text(path)?,
            View::Scanned => self.code(path)?,
        };
        let Value::String(s) = needle else {
            return Ok(false);
        };
        Ok(source.zip(s.to_str()).is_some_and(|(src, s)| {
            let s = flat(s);
            !s.is_empty() && flat(src).contains(&s)
        }))
    }
    #[cfg(test)]
    pub(crate) fn parsed(&self, name: &Text) -> bool {
        self.files
            .get(name)
            .and_then(|r| r.as_ref().ok())
            .and_then(Option::as_ref)
            .is_some_and(|s| s.spans.get().is_some())
    }
}
