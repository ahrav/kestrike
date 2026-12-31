//! A census trusts its caller's source tree. Each spelling identifies one reading for the store's lifetime.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::control_text::lexed;
use crate::json::Value;
use crate::paths::pure_bytes;
use crate::production_text::{Analysis, analyzed};
use crate::python;
use crate::text::{LONE_RETURN, Text, lone_return, newlines, words};

use super::spans::{Span, enclosing_fns};

/// A terminal census error. Any refusals delivered before the error remain in the sink.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// An array or object cannot enter the set of requested paths.
    UnhashablePath,
    /// A surrogate in a source name has no filesystem byte representation.
    PathEncoding,
    /// NUL ends the source lookup before the filesystem can report absence.
    PathNul,
    /// Buffer allocation failure ends the census; filesystem errors leave a path unreadable.
    SourceMemory,
    /// The source file contains invalid UTF-8.
    SourceEncoding,
    /// A source holds a carriage return with no line feed behind it, or a literal that the mask opens
    /// elsewhere than the compiler does. The text names the file and the reason.
    SourceForm(String),
    /// Span lookup requires a readable source, including for an empty span list.
    MissingSpanSource,
    /// The requested list of paths contains a non-text glob entry.
    GlobEntry,
    /// Wildcards require a relative path; a literal absolute entry passes through.
    AbsoluteGlob,
    /// An embedded `**` or descending bracket range ends expansion before lookup.
    GlobPattern,
    /// `path` identifies the status check or listing that stopped traversal.
    GlobIo {
        path: PathBuf,
        kind: io::ErrorKind,
        errno: Option<i32>,
    },
    /// The rejected entry identifies which traversal reached the depth limit.
    GlobDepth {
        entry: Text,
        limit: usize,
    },
    /// An entry without object members ends iteration after any earlier refusals.
    WordEntry,
    /// A scanned list names a file whose source is unavailable.
    SiteSource(Text),
    /// A name the scans match holds a surrogate.
    NameEncoding,
    /// A writer's `via` is a number, a boolean, a list or an object.
    Via,
    /// A declared-read lookup encounters `null`, a number or a boolean in a surface's `reads`.
    Reads,
    /// A writer's `path` is a list or an object.
    WriterPath,
    /// A surface's `foreign` is `null`, a number or a boolean, or one of its entries holds a list or an object.
    Foreign,
    /// A static's name contains a non-word character.
    StaticName(Text),
    /// Catalog errors include a non-object catalog or record, a missing `records` member, a record without
    /// `id`, `job`, `tests` or `controls`, a collection Python cannot iterate, a control without `test`, and a
    /// list or an object as an id or a test.
    Catalog,
    /// A check or a witness test is a list or an object.
    Unhashable,
    /// A surface's `operations` or `writers` is a value Python cannot iterate.
    Listed,
    /// The witness reader failed with this message.
    Witness(String),
    Surface(Text, Box<End>),
}

impl std::fmt::Display for End {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            End::UnhashablePath => "a list or an object names a source path".to_owned(),
            End::PathEncoding => "a source path holds a surrogate".to_owned(),
            End::PathNul => "a source path holds a NUL".to_owned(),
            End::SourceMemory => "a source read cannot reserve its memory".to_owned(),
            End::SourceEncoding => "a source is no UTF-8 text".to_owned(),
            End::SourceForm(reason) => reason.clone(),
            End::MissingSpanSource => "the fn spans of an unreadable source are asked".to_owned(),
            End::GlobEntry => "a list of paths holds an entry that is no text".to_owned(),
            End::AbsoluteGlob => "a glob names an absolute path".to_owned(),
            End::GlobPattern => "a glob holds an embedded ** or a descending range".to_owned(),
            End::GlobIo { path, kind, errno } => format!(
                "the glob cannot read {}: {kind:?}{}",
                path.display(),
                errno.map_or_else(String::new, |e| format!(" (errno {e})"))
            ),
            End::GlobDepth { entry, limit } => {
                format!("the glob {} passes {limit} levels", entry.repr())
            }
            End::WordEntry => "a words entry is no object".to_owned(),
            End::SiteSource(name) => format!("{} reads as no source", name.repr()),
            End::NameEncoding => "a scanned name holds a surrogate".to_owned(),
            End::Via => "a writer's via is no text".to_owned(),
            End::Reads => "a surface's reads cannot be searched".to_owned(),
            End::WriterPath => "a writer's path is a list or an object".to_owned(),
            End::Foreign => "a surface's foreign entries cannot be read".to_owned(),
            End::StaticName(name) => format!("the static name {} is no word", name.repr()),
            End::Catalog => "the catalog's records cannot be read".to_owned(),
            End::Unhashable => "a check or a witness test is a list or an object".to_owned(),
            End::Listed => "a surface's operations or writers cannot be iterated".to_owned(),
            End::Witness(error) => format!("the witness reader failed: {error}"),
            End::Surface(name, inner) => format!("surface {}: {inner}", name.repr()),
        };
        f.write_str(&text)
    }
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
    other: Vec<Value>,
    pub(super) globs: HashMap<Vec<Text>, Arc<[Text]>>,
    pub(super) definitions: HashMap<(Text, Text), Option<String>>,
    pub(super) accessors: HashMap<Text, Vec<(Text, String)>>,
    #[cfg(test)]
    pub(crate) overlay: HashMap<Text, Arc<(String, Analysis)>>,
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

#[cfg(test)]
thread_local! {
    pub(super) static OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static FAIL_CLOSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static STATUS_ERROR: std::cell::Cell<Option<io::Error>> = const { std::cell::Cell::new(None) };
    pub(super) static READ_ERROR: std::cell::Cell<Option<io::Error>> = const { std::cell::Cell::new(None) };
}

fn close_source(file: File) -> io::Result<()> {
    crate::fixtures::close(file)?;
    #[cfg(test)]
    if FAIL_CLOSE.replace(false) {
        return Err(io::Error::other("source close"));
    }
    Ok(())
}

pub(super) fn read_complete(read: io::Result<usize>, close: io::Result<()>) -> Result<bool, End> {
    match (read, close) {
        (Ok(_), Ok(())) => Ok(true),
        (Err(e), Ok(()))
            if e.kind() == io::ErrorKind::OutOfMemory && e.raw_os_error().is_none() =>
        {
            Err(End::SourceMemory)
        }
        _ => Ok(false),
    }
}

fn read(top: &Path, name: &Text) -> Result<Option<Source>, End> {
    let os = name.to_os().ok_or(End::PathEncoding)?;
    if os.as_bytes().contains(&0) {
        return Err(End::PathNul);
    }
    let path = pure_bytes(os.as_bytes());
    #[cfg(test)]
    OPENS.set(OPENS.get() + 1);
    let path = top.join(OsStr::from_bytes(&path));
    let Ok(file) = File::open(&path) else {
        return Ok(None);
    };
    read_opened(file, &path)
}

/// The source `file` as the compiler reads it: a carriage return with no line feed behind it, which
/// the compiler reads on through in a line comment, ends the census, and the interpreter line of the
/// file at `path` is blank ([`lexed`]).
pub(super) fn read_opened(mut file: File, path: &Path) -> Result<Option<Source>, End> {
    let mut bytes = Vec::new();
    let status = file.metadata();
    #[cfg(test)]
    let status = STATUS_ERROR.take().map_or(status, Err);
    let read = (|| {
        match status {
            Ok(meta) if meta.is_dir() => return Err(io::ErrorKind::IsADirectory.into()),
            Err(err) if err.raw_os_error() == Some(libc::EBADF) => return Err(err),
            _ => (),
        }
        #[cfg(test)]
        if let Some(err) = READ_ERROR.take() {
            return Err(err);
        }
        file.read_to_end(&mut bytes)
    })();
    if !read_complete(read, close_source(file))? {
        return Ok(None);
    }
    let text = String::from_utf8(bytes).map_err(|_| End::SourceEncoding)?;
    if let Some(line) = lone_return(&text) {
        let place = path.display();
        return Err(End::SourceForm(format!(
            "{place}: line {line}: {LONE_RETURN}"
        )));
    }
    let original = lexed(newlines(text), path);
    let original = original.map_err(|error| End::SourceForm(error.to_string()))?;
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
            definitions: HashMap::new(),
            accessors: HashMap::new(),
            #[cfg(test)]
            overlay: HashMap::new(),
        }
    }

    /// Set members have no defined order. Text paths retain their original spellings.
    pub fn seen(&self) -> impl Iterator<Item = Value> + '_ {
        self.files
            .keys()
            .cloned()
            .map(Value::String)
            .chain(self.other.iter().cloned())
    }

    /// The first reading of a spelling, including an unreadable file, lasts for this census.
    pub fn load(&mut self, path: &Value) -> Result<Option<&Source>, End> {
        match path {
            Value::String(name) => {
                if !self.files.contains_key(name) {
                    #[cfg(test)]
                    let read = |top: &Path, name: &Text| match self.overlay.get(name) {
                        Some(parts) => Ok(Some(Source {
                            original: parts.0.clone(),
                            analysis: parts.1.clone(),
                            spans: OnceCell::new(),
                        })),
                        None => read(top, name),
                    };
                    let source = read(&self.top, name);
                    self.files.insert(name.clone(), source);
                }
                self.files[name]
                    .as_ref()
                    .map(Option::as_ref)
                    .map_err(Clone::clone)
            }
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
    pub(crate) fn sources(
        &self,
        known: impl Fn(&Text) -> bool,
    ) -> Vec<(Text, Arc<(String, Analysis)>)> {
        self.files
            .iter()
            .filter(|(name, _)| !known(name))
            .filter_map(|(name, source)| {
                let source = source.as_ref().ok()?.as_ref()?;
                Some((
                    name.clone(),
                    Arc::new((source.original.clone(), source.analysis.clone())),
                ))
            })
            .collect()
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
