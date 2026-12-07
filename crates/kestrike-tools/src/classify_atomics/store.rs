//! A census trusts its caller's source tree. Each spelling identifies one reading for the store's lifetime.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::json::Value;
use crate::paths::pure_bytes;
use crate::production_text::{Analysis, analyzed};
use crate::python;
use crate::text::{Text, newlines, words};

use super::spans::{Span, enclosing_fns};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    UnhashablePath,
    PathEncoding,
    PathNul,
    SourceEncoding,
    MissingSpanSource,
    GlobEntry,
    AbsoluteGlob,
    GlobPattern,
    GlobIo,
    WordEntry,
    PatternSize,
}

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

pub struct Store {
    pub(super) top: PathBuf,
    files: HashMap<Text, Result<Option<Source>, End>>,
    other: Vec<Value>,
    pub(super) globs: HashMap<Vec<Text>, Vec<Text>>,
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
    let Ok(bytes) = fs::read(top.join(OsStr::from_bytes(&path))) else {
        return Ok(None);
    };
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
            other: Vec::new(),
            globs: HashMap::new(),
        }
    }

    pub fn seen(&self) -> impl Iterator<Item = Value> + '_ {
        self.files
            .keys()
            .cloned()
            .map(Value::String)
            .chain(self.other.iter().cloned())
    }

    pub fn load(&mut self, path: &Value) -> Result<Option<&Source>, End> {
        match path {
            Value::String(name) => self
                .files
                .entry(name.clone())
                .or_insert_with(|| read(&self.top, name))
                .as_ref()
                .map(Option::as_ref)
                .map_err(|e| *e),
            Value::Object(_) | Value::Array(_) => Err(End::UnhashablePath),
            _ => {
                if !self.other.iter().any(|v| python::same(v, path)) {
                    self.other.push(path.clone());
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
    pub fn holds(&mut self, path: &Value, needle: &Value, scanned: bool) -> Result<bool, End> {
        let source = if scanned {
            self.code(path)?
        } else {
            self.text(path)?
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
