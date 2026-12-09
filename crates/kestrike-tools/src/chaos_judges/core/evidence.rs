//! `Evidence::open` opens the run directory once with `O_NOFOLLOW` and lists it once.
//! `Evidence::read` opens each file relative to the directory and retains the SHA-256 digest of its
//! first successful read. Each read observes the file at the time of that call.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{File, FileType};
use std::io;
use std::os::fd::AsFd as _;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::json::{Object, Text, Value};
use crate::paths::{join, normalize, pure_os, split};
use crate::python::hexdigest;
use crate::text::text;

use super::read::{class_of, entry_of, words_of};
use super::values::{cut, fault, quoted};
use super::{
    Code, EVIDENCE_BYTES, INCOMPLETE, INVALID, ParseError, ReadError, Verdict, parse_within,
    read_regular,
};

const NO_RECORD: &str = "the run wrote no run.json, so it stopped before campaign started";

/// `RECORD_LEVELS` limits array and object nesting in `run.json`, which the interpreter reads two
/// call levels below the ledger.
const RECORD_LEVELS: usize = 990;

/// `DOCUMENT_LEVELS` limits array and object nesting in the other JSON documents, where
/// `chaos/judges/core/validity.py` first reads them: five call levels below the ledger.
const DOCUMENT_LEVELS: usize = 987;

/// The depth of the interpreter's call stack inside `Evidence.status` where
/// `chaos/judges/core/validity.py` first calls it. The script reads the sweep status 994 less this
/// depth levels deep.
pub(super) const STATUS_FRAME: usize = 7;

/// `LINE_LEVELS` limits array and object nesting in each JSON-lines record, where
/// `chaos/judges/core/validity.py` first reads one: six call levels below the ledger.
const LINE_LEVELS: usize = 986;

pub(super) enum Unread {
    /// `read` returns `Absent` if `name.to_os()` returns `None` or the regular-file listing omits `name`.
    Absent,
    Refused(ReadError),
}

/// One run's evidence directory, opened and listed once. `open` keeps the first listed name in code
/// point order that the listing did not identify as a regular file as an `INVALID` verdict, which
/// [`Evidence::problem`] gives and [`Evidence::check`] returns ahead of its rules.
#[derive(Debug)]
pub struct Evidence {
    directory: File,
    name: Text,
    pub(super) run: Rc<Object>,
    pub(super) problem: Option<Verdict>,
    regular: Vec<Text>,
    links: Vec<Text>,
    digests: BTreeMap<Text, String>,
    refused: BTreeSet<Text>,
    objects: BTreeMap<String, Rc<Object>>,
    lines: BTreeMap<String, Rc<Vec<Value>>>,
    /// [`Evidence::judged_as`] overrides the copied sweep status for `body` when given `Some(status)`.
    pub(super) status: Option<Object>,
    /// The depth of the interpreter's call stack inside the script's `Evidence.status` where the
    /// judge's script first calls it; [`Family::status_frame`] gives it.
    ///
    /// [`Family::status_frame`]: super::judge::Family::status_frame
    pub(super) status_frame: usize,
    /// The number of the descriptor the script's interpreter opens for an evidence file: 4 behind
    /// the evidence directory alone, and 5 where a receipt's directory is open too.
    pub(super) file_descriptor: usize,
}

fn unreadable(name: &str, class: &str, words: &Text) -> Verdict {
    let detail = text!(name, " is unreadable: ", class, ": ", cut(words, 120));
    Verdict::new(INVALID, detail)
}

fn absent(error: &ReadError) -> bool {
    matches!(error, ReadError::System(error) if error.kind() == io::ErrorKind::NotFound)
}

fn refused(name: &str, error: &ReadError, descriptor: usize) -> Verdict {
    let (class, words) = error.raised(&Text::from(name), descriptor);
    unreadable(name, class, &words)
}

fn unparsed(name: &str, error: &ParseError) -> Verdict {
    if error.memory() {
        return fault("MemoryError: ");
    }
    unreadable(name, error.class(), &Text::from(error.to_string()))
}

/// `kind` is an entry's kind as the listing read it, and `None` for an entry that left the directory
/// before its kind was read.
fn kind(read: io::Result<FileType>) -> io::Result<Option<FileType>> {
    match read {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        read => read.map(Some),
    }
}

/// `listed` gives each entry's name with its kind, read without following a link, in code point order
/// of the names. It lists the entry of `directory` under procfs (`entry_of`), the directory that
/// `directory` holds open, so it needs `/proc`.
fn listed(directory: &File) -> io::Result<Vec<(Text, Option<FileType>)>> {
    let through = entry_of(directory.as_fd());
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(through)? {
        let entry = entry?;
        entries.push((Text::from_os(&entry.file_name()), kind(entry.file_type())?));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(entries)
}

/// `run_name` is the last name of `pure` once it is absolute and folded as text. `here` gives the working
/// directory. `run_name` calls `here` only when `pure` is relative.
fn run_name(pure: &[u8], here: impl FnOnce() -> io::Result<PathBuf>) -> Result<Text, Verdict> {
    let absolute = if pure.starts_with(b"/") {
        normalize(pure)
    } else {
        let here = here().map_err(|error| {
            let (class, words) = (class_of(&error), words_of(&error, None));
            fault(&format!("{class}: {words}"))
        })?;
        normalize(&join(here.as_os_str().as_bytes(), pure))
    };
    Ok(Text::from_os(&OsString::from_vec(split(&absolute).1)))
}

impl Evidence {
    /// # Errors
    ///
    /// `open` returns `INCOMPLETE` if the directory or its `run.json` is absent, and `INVALID` if the
    /// directory open fails for a reason other than `NotFound`, listing fails, or `run.json` is listed
    /// as nonregular, is unreadable, or fails to parse as a JSON object. A relative `directory` under a
    /// working directory that fails to resolve gives the `INVALID` verdict of a judge fault.
    pub fn open(directory: &Path) -> Result<Self, Verdict> {
        let missing = || Verdict::new(INCOMPLETE, NO_RECORD);
        let pure = pure_os(directory.as_os_str().as_bytes());
        let name = run_name(&pure, std::env::current_dir)?;
        let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let opened = File::options()
            .read(true)
            .custom_flags(flags)
            .open(OsString::from_vec(pure));
        let directory = opened.map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => missing(),
            _ => {
                let rule = "the evidence directory is no directory of its own, or is a link: ";
                Verdict::new(INVALID, text!(rule, class_of(&error)))
            }
        })?;
        let entries = listed(&directory).map_err(|error| {
            let rule = "the evidence directory is unreadable: ";
            Verdict::new(INVALID, text!(rule, class_of(&error)))
        })?;
        let is = |entry: &(Text, Option<FileType>), kind: fn(&FileType) -> bool| {
            entry.1.as_ref().is_some_and(kind)
        };
        let nonregular = |entry: &&(Text, Option<FileType>)| !is(entry, FileType::is_file);
        let problem = entries.iter().find(nonregular).map(|(other, _)| {
            let (rule, kind) = (
                "the evidence directory holds ",
                ", which is no regular file",
            );
            Verdict::new(INVALID, text!(rule, quoted(other), kind))
        });
        match entries.iter().find(|(name, _)| *name == "run.json") {
            None => return Err(missing()),
            Some(entry) if nonregular(&entry) => {
                let rule = "the evidence directory's run.json is no regular file";
                return Err(Verdict::new(INVALID, rule));
            }
            Some(_) => {}
        }
        let names = |kind: fn(&FileType) -> bool| -> Vec<Text> {
            let picked = entries.iter().filter(|entry| is(entry, kind));
            picked.map(|entry| entry.0.clone()).collect()
        };
        let mut evidence = Self {
            directory,
            name,
            run: Rc::default(),
            problem,
            regular: names(FileType::is_file),
            links: names(FileType::is_symlink),
            digests: BTreeMap::new(),
            refused: BTreeSet::new(),
            objects: BTreeMap::new(),
            lines: BTreeMap::new(),
            status: None,
            status_frame: STATUS_FRAME,
            file_descriptor: 4,
        };
        evidence.run = evidence.json("run.json", INCOMPLETE, &Text::from(NO_RECORD))?;
        Ok(evidence)
    }

    /// `name` returns the final component of the normalized absolute path as `Text`.
    pub fn name(&self) -> &Text {
        &self.name
    }

    pub fn run(&self) -> &Object {
        &self.run
    }

    /// `problem` is the kept verdict of a listed entry that is no regular file.
    pub fn problem(&self) -> Option<&Verdict> {
        self.problem.as_ref()
    }

    /// `descriptor` returns the number the script's interpreter gives the descriptor it opens for an
    /// evidence file.
    fn descriptor(&self) -> usize {
        self.file_descriptor
    }

    /// Only a `read_regular` error marks `name` as refused. The first successful read fixes its digest.
    pub(super) fn read(&mut self, name: &Text) -> Result<Vec<u8>, Unread> {
        let listed = |_: &_| self.regular.binary_search(name).is_ok();
        let path = name.to_os().filter(listed);
        let Some(path) = path else {
            return Err(Unread::Absent);
        };
        match read_regular(
            Some(self.directory.as_fd()),
            Path::new(&path),
            EVIDENCE_BYTES,
        ) {
            Ok(data) => {
                let digest = || hexdigest(&data);
                self.digests.entry(name.clone()).or_insert_with(digest);
                Ok(data)
            }
            Err(error) => {
                self.refused.insert(name.clone());
                Err(Unread::Refused(error))
            }
        }
    }

    /// # Errors
    ///
    /// `json` returns the verdict `missing` with `reason` for an absent file, and `INVALID` for a file
    /// that a read or the parse refuses or that holds another value than an object.
    pub(super) fn json(
        &mut self,
        name: &str,
        missing: Code,
        reason: &Text,
    ) -> Result<Rc<Object>, Verdict> {
        if let Some(kept) = self.objects.get(name) {
            return Ok(Rc::clone(kept));
        }
        let data = match self.read(&Text::from(name)) {
            Ok(data) => data,
            Err(Unread::Refused(error)) if !absent(&error) => {
                return Err(refused(name, &error, self.descriptor()));
            }
            Err(_) => return Err(Verdict::new(missing, reason.clone())),
        };
        let levels = match name {
            "run.json" => RECORD_LEVELS,
            "sweep-status.json" => 994usize.saturating_sub(self.status_frame),
            _ => DOCUMENT_LEVELS,
        };
        let value = parse_within(&data, levels).map_err(|error| unparsed(name, &error))?;
        let Value::Object(value) = value else {
            return Err(Verdict::new(INVALID, text!(name, " is not a JSON object")));
        };
        let kept = Rc::new(value);
        self.objects.insert(name.to_owned(), Rc::clone(&kept));
        Ok(kept)
    }

    /// `lines` reads a file of one JSON value a line. A frame that holds only spaces, tabs, carriage
    /// returns, vertical tabs and form feeds is left out.
    ///
    /// # Errors
    ///
    /// `lines` returns `INVALID` for an absent file, a refused read, a last frame without its line feed
    /// and a frame that the parse refuses.
    pub(super) fn lines(&mut self, name: &str) -> Result<Rc<Vec<Value>>, Verdict> {
        if let Some(kept) = self.lines.get(name) {
            return Ok(Rc::clone(kept));
        }
        let descriptor = self.descriptor();
        let data = self
            .read(&Text::from(name))
            .map_err(|unread| match unread {
                Unread::Absent => unreadable(name, "FileNotFoundError", &Text::from(name)),
                Unread::Refused(error) => refused(name, &error, descriptor),
            })?;
        let Some(framed) = data
            .strip_suffix(b"\n")
            .or(data.is_empty().then_some(&[][..]))
        else {
            let words = Text::from("its last record has no line feed");
            return Err(unreadable(name, "ValueError", &words));
        };
        let blank = |frame: &&[u8]| frame.iter().all(|byte| b" \t\r\x0b\x0c".contains(byte));
        let frames = framed
            .split(|&byte| byte == b'\n')
            .filter(|frame| !blank(frame));
        let mut records = Vec::new();
        for frame in frames {
            let record =
                parse_within(frame, LINE_LEVELS).map_err(|error| unparsed(name, &error))?;
            records.try_reserve(1).map_err(|_| fault("MemoryError: "))?;
            records.push(record);
        }
        let kept = Rc::new(records);
        self.lines.insert(name.to_owned(), Rc::clone(&kept));
        Ok(kept)
    }

    /// `read_digests` maps each listed link to `null` and each file read so far to its digest, in code
    /// point order of the names.
    pub fn read_digests(&self) -> Object {
        let mut named: BTreeMap<&Text, Value> =
            self.links.iter().map(|name| (name, Value::Null)).collect();
        for (name, digest) in &self.digests {
            named.insert(name, Value::String(Text::from(digest.as_str())));
        }
        let mut digests = Object::new();
        for (name, digest) in named {
            digests.insert(name.clone(), digest);
        }
        digests
    }

    /// `digests` reads each listed regular file that has neither a digest nor a refused read, in the
    /// listing's order, and then gives [`Evidence::read_digests`].
    ///
    /// # Errors
    ///
    /// `digests` continues after `Unread::Absent` and returns on the first `Unread::Refused`. A system
    /// error's text ends with the quoted name of the file, and a file that became a directory gives
    /// the text of [`ReadError::raised`].
    pub fn digests(&mut self) -> Result<Object, ReadError> {
        let descriptor = self.descriptor();
        for name in self.regular.clone() {
            if self.digests.contains_key(&name) || self.refused.contains(&name) {
                continue;
            }
            match self.read(&name) {
                Err(Unread::Refused(ReadError::System(error))) => {
                    let named = words_of(&error, Some(&name)).to_string();
                    return Err(ReadError::System(io::Error::new(error.kind(), named)));
                }
                Err(Unread::Refused(error @ ReadError::Directory(_))) => {
                    let (_, words) = error.raised(&name, descriptor);
                    return Err(ReadError::System(io::Error::other(words.to_string())));
                }
                Err(Unread::Refused(error)) => return Err(error),
                _ => {}
            }
        }
        Ok(self.read_digests())
    }

    /// `judged_as` runs `body` with `run` as the run record and, where `status` is given, with it as the
    /// answer of [`Evidence::status`]; with no `status` the body keeps the answer in force at the call.
    /// When `body` returns or unwinds, `judged_as` restores the previous run record, and the previous
    /// answer where `status` was given. `judged_as` takes a given `status` as it is: the caller derives
    /// it from the answer of [`Evidence::status`] on this evidence.
    pub fn judged_as<T>(
        &mut self,
        run: Object,
        status: Option<Object>,
        body: impl FnOnce(&mut Self) -> T,
    ) -> T {
        struct Outer<'a>(&'a mut Evidence, Rc<Object>, Option<Option<Object>>);
        impl Drop for Outer<'_> {
            fn drop(&mut self) {
                std::mem::swap(&mut self.0.run, &mut self.1);
                if let Some(status) = self.2.take() {
                    self.0.status = status;
                }
            }
        }
        let run = std::mem::replace(&mut self.run, Rc::new(run));
        let status = status.map(|given| self.status.replace(given));
        let outer = Outer(self, run, status);
        body(&mut *outer.0)
    }
}

#[cfg(test)]
#[path = "evidence_tests.rs"]
mod tests;
