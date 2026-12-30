//! `Evidence::open` opens the run directory once with `O_NOFOLLOW` and lists it once.
//! `Evidence::read` opens each file relative to the directory and retains the SHA-256 digest of its
//! first successful read. Each read observes the file at the time of that call.
//!
//! The evidence holds each listed name as the process's codec decodes it
//! ([`locale::decode`]), as the script's interpreter decodes a listed name with the codec of its
//! locale, and opens a file by the bytes [`locale::encode`] gives for its name.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::fd::AsFd as _;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use sha2::{Digest as _, Sha256};

use crate::chaos_contract::locale;
use crate::json::{Object, Text, Value};
use crate::paths::{join, normalize, pure_os, split};
use crate::python::hex;
use crate::text::{text, try_format, try_text};
use crate::tools::chaos_validate_contract::fallible;

use super::interpreter;
use super::read::{Kind, class_of, listed_under, read_regular, words_of};
use super::values::{fault, try_cut, try_quoted};
use super::{
    Code, EVIDENCE_BYTES, INCOMPLETE, INVALID, ParseError, ReadError, Verdict, parse_within,
};

#[path = "run_record.rs"]
mod run_record;
use run_record::Record;

const NO_RECORD: &str = "the run wrote no run.json, so it stopped before campaign started";

/// `RECORD_LEVELS` limits array and object nesting in `run.json`, which the interpreter reads two
/// call levels below the ledger.
const RECORD_LEVELS: usize = 990;

/// `DOCUMENT_LEVELS` limits array and object nesting in a JSON document outside the reads of
/// [`Frames`].
const DOCUMENT_LEVELS: usize = 987;

/// The depth of the interpreter's call stack inside `Evidence.status` where
/// `chaos/judges/core/validity.py` first calls it. The script reads the sweep status 994 less this
/// depth levels deep.
pub(super) const STATUS_FRAME: usize = 7;

/// `LINE_LEVELS` limits array and object nesting in each record of a JSON-lines file outside the
/// reads of [`Frames`].
const LINE_LEVELS: usize = 986;

/// The depths of the interpreter's call stack at which a judge's script first makes each read,
/// counting the script's module as 1. The interpreter ends a read past its 1,000 calls, so each
/// depth limits array and object nesting: a JSON document read by a method at depth `d` takes
/// 994 less `d` nested arrays, and a JSON-lines record takes 993 less `d`. Nested objects read one
/// level less, since the interpreter calls the script's `unique` as each object closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frames {
    /// The depth inside `Evidence.status` at the script's first call of it.
    pub status: usize,
    /// The depth inside `recorded` of `common.py`, which makes the script's first call of
    /// `Evidence.findings` and calls `swept_setup`.
    pub recorded: usize,
    /// The depth inside `Evidence.history` at the script's first call of it.
    pub history: usize,
    /// The depth inside `Evidence.suspects` at the script's first call of it.
    pub suspects: usize,
}

impl Frames {
    /// `under` gives the depths of a script whose `recorded` runs at depth `recorded` and makes
    /// the first call of each read.
    pub const fn under(recorded: usize) -> Self {
        Self {
            status: recorded + 1,
            recorded,
            history: recorded + 1,
            suspects: recorded + 1,
        }
    }
}

/// The depths of `chaos/judges/core/validity.py`, whose `recorded` runs at depth 6.
pub const FRAMES: Frames = Frames::under(STATUS_FRAME - 1);

pub(super) enum Unread {
    /// `read` returns `Absent` if [`locale::encode`] gives no bytes for `name` or the regular-file
    /// listing omits `name`.
    Absent,
    Refused(ReadError),
}

#[derive(Debug)]
struct Regular {
    name: Text,
    digest: Option<[u8; 32]>,
    refused: bool,
}

/// One run's evidence directory, opened and listed once. `open` keeps the first listed name in code
/// point order that the listing did not identify as a regular file as an `INVALID` verdict, which
/// [`Evidence::problem`] gives and [`Evidence::check`] returns ahead of its rules.
#[derive(Debug)]
pub struct Evidence {
    directory: File,
    name: Text,
    run: Record,
    pub(super) problem: Option<Verdict>,
    regular: Vec<Regular>,
    links: Vec<Text>,
    objects: HashMap<String, Rc<Object>>,
    lines: HashMap<String, Rc<Vec<Value>>>,
    /// [`Evidence::judged_as`] overrides the copied sweep status for `body` when given `Some(status)`.
    pub(super) status: Option<Object>,
    /// The depths of the interpreter's call stack at the first reads of the judge's script, which
    /// [`Family::frames`] gives.
    ///
    /// [`Family::frames`]: super::judge::Family::frames
    pub(super) frames: Frames,
    /// The number of the descriptor the script's interpreter opens for an evidence file: 4 behind
    /// the evidence directory alone, and 5 where a receipt's directory is open too.
    pub(super) file_descriptor: usize,
}

fn unreadable(name: &str, class: &str, words: &Text) -> Verdict {
    match try_cut(words, 120) {
        Ok(words) => try_text!(name, " is unreadable: ", class, ": ", words)
            .map(|detail| Verdict::new(INVALID, detail))
            .unwrap_or_else(Verdict::from),
        Err(refused) => refused,
    }
}

fn absent(error: &ReadError) -> bool {
    matches!(error, ReadError::System(error) | ReadError::Opened(error)
        if error.kind() == io::ErrorKind::NotFound)
}

fn refused(name: &str, error: &ReadError, descriptor: usize) -> Verdict {
    if matches!(error, ReadError::Memory) {
        return fault("MemoryError: ");
    }
    let path = match try_text!(name) {
        Ok(path) => path,
        Err(error) => return error.into(),
    };
    let (class, words) = error.raised(&path, descriptor);
    unreadable(name, class, &words)
}

fn unparsed(name: &str, error: &ParseError) -> Verdict {
    if error.memory() {
        interpreter::exhaust();
        return fault("MemoryError: ");
    }
    error
        .try_words()
        .map(|words| unreadable(name, error.class(), &Text::from(words)))
        .unwrap_or_else(Verdict::from)
}

/// `listed` gives each entry's name with its kind, read without following a link, in code point order
/// of the names. It lists the directory that `directory` holds open through the descriptor
/// ([`listed_under`]).
fn listed(directory: &File) -> io::Result<Vec<(Text, Option<Kind>)>> {
    let read = listed_under(directory.as_fd())?;
    let mut entries: Vec<(Text, Option<Kind>)> = Vec::new();
    fallible(|| entries.try_reserve_exact(read.len()))
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    entries.extend(
        read.into_iter()
            .map(|(name, kind)| (locale::decode(&name), kind)),
    );
    entries.sort_unstable_by(|left, right| left.0.cmp(&right.0));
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
            try_format(format_args!("{class}: {words}"))
                .map(|what| fault(&what))
                .unwrap_or_else(Verdict::from)
        })?;
        normalize(&join(here.as_os_str().as_bytes(), pure))
    };
    Ok(locale::decode(&OsString::from_vec(split(&absolute).1)))
}

pub(super) fn entered(directory: &Path) -> io::Result<File> {
    let pure = pure_os(directory.as_os_str().as_bytes());
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    File::options()
        .read(true)
        .custom_flags(flags)
        .open(OsString::from_vec(pure))
}

impl Evidence {
    /// # Errors
    ///
    /// `open` returns `INCOMPLETE` if the directory or its `run.json` is absent, and `INVALID` if the
    /// directory open fails for a reason other than `NotFound`, listing fails, or `run.json` is listed
    /// as nonregular, is unreadable, or fails to parse as a JSON object. A relative `directory` under a
    /// working directory that fails to resolve, and a listing that ends with an error of kind
    /// `OutOfMemory` and no system error number, give the `INVALID` verdict of a judge fault.
    ///
    /// The evidence reads each file as deep as `chaos/judges/core/validity.py` does ([`FRAMES`])
    /// until [`Evidence::read_as`] installs the depths of another family. The
    /// `IsADirectoryError` of an evidence file that is a directory names descriptor 4, the number
    /// the script's interpreter opens the file as behind the evidence directory alone.
    pub fn open(directory: &Path) -> Result<Self, Verdict> {
        Self::open_under(directory, 4)
    }

    /// `open_under` is [`Evidence::open`] where the script's interpreter opens each evidence file
    /// as the descriptor `file_descriptor`, from the first read of `run.json` on: 5 where a
    /// receipt's directory is open too.
    pub(super) fn open_under(directory: &Path, file_descriptor: usize) -> Result<Self, Verdict> {
        let mut evidence = Self::listed_as(directory, file_descriptor)?;
        evidence.run = evidence.load_record()?;
        Ok(evidence)
    }

    /// `listed_as` opens and lists `directory` as [`Evidence::open_under`] does and gives the
    /// evidence ahead of its first read, with an empty run record.
    fn listed_as(directory: &Path, file_descriptor: usize) -> Result<Self, Verdict> {
        let missing = || Verdict::new(INCOMPLETE, NO_RECORD);
        let pure = pure_os(directory.as_os_str().as_bytes());
        let name = run_name(&pure, std::env::current_dir)?;
        let directory = entered(directory).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => missing(),
            _ => {
                let rule = "the evidence directory is no directory of its own, or is a link: ";
                Verdict::new(INVALID, text!(rule, class_of(&error)))
            }
        })?;
        // A refused reservation of the listing is an error of kind `OutOfMemory` without a number;
        // a system call that fails with `ENOMEM` carries its number and is an `OSError` in the script.
        let unreserved = |error: &io::Error| {
            error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none()
        };
        let entries = listed(&directory).map_err(|error| match unreserved(&error) {
            true => fault("MemoryError: "),
            false => {
                let rule = "the evidence directory is unreadable: ";
                Verdict::new(INVALID, text!(rule, class_of(&error)))
            }
        })?;
        let is = |entry: &(Text, Option<Kind>), kind: Kind| entry.1 == Some(kind);
        let nonregular = |entry: &&(Text, Option<Kind>)| !is(entry, Kind::Regular);
        let problem = if let Some((other, _)) = entries.iter().find(nonregular) {
            let (rule, kind) = (
                "the evidence directory holds ",
                ", which is no regular file",
            );
            Some(Verdict::new(
                INVALID,
                try_text!(rule, try_quoted(other)?, kind)?,
            ))
        } else {
            None
        };
        match entries.iter().find(|(name, _)| *name == "run.json") {
            None => return Err(missing()),
            Some(entry) if nonregular(&entry) => {
                let rule = "the evidence directory's run.json is no regular file";
                return Err(Verdict::new(INVALID, rule));
            }
            Some(_) => {}
        }
        let mut regular = Vec::new();
        let mut links = Vec::new();
        for (name, kind) in entries {
            match kind {
                Some(Kind::Regular) => {
                    if regular
                        .last()
                        .is_some_and(|file: &Regular| file.name == name)
                    {
                        continue;
                    }
                    regular.try_reserve(1)?;
                    regular.push(Regular {
                        name,
                        digest: None,
                        refused: false,
                    });
                }
                Some(Kind::Link) => {
                    links.try_reserve(1)?;
                    links.push(name);
                }
                _ => {}
            }
        }
        Ok(Self {
            directory,
            name,
            run: Record::View(Object::new()),
            problem,
            regular,
            links,
            objects: HashMap::new(),
            lines: HashMap::new(),
            status: None,
            frames: FRAMES,
            file_descriptor,
        })
    }

    /// `read_as` installs `frames`, the depths of a family's script, for the reads that follow.
    /// [`judge`](super::judge::judge) installs [`Family::frames`](super::judge::Family::frames)
    /// ahead of the family's decision; a caller of `Family::decide` on evidence it opened itself
    /// does the same.
    pub fn read_as(&mut self, frames: Frames) {
        self.frames = frames;
    }

    /// `name` returns the final component of the normalized absolute path as `Text`.
    pub fn name(&self) -> &Text {
        &self.name
    }

    /// `full_run` decodes the complete record in document order or borrows the current override.
    /// A reservation refused during decoding gives an invalid judge-fault verdict.
    pub fn full_run(&self) -> Result<std::borrow::Cow<'_, Object>, Verdict> {
        self.run.whole()
    }

    /// `run_member` decodes and caches the named field on first use. An absent field gives
    /// `Ok(None)`; a refused reservation gives a judge fault. The file's fields read from the
    /// bytes already hashed. During `judged_as`, the supplied object provides every field.
    pub fn run_member(&self, key: &Text) -> Result<Option<&Value>, Verdict> {
        self.run.get(key)
    }

    pub(in crate::chaos_judges) fn field(&self, key: &str) -> Result<&Value, Verdict> {
        self.run.field(key)
    }

    pub(super) fn header(&self, key: &str) -> &Value {
        self.run.header(key)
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

    /// A `read_regular` error other than [`ReadError::Memory`] marks `name` as refused. The first
    /// successful read fixes its digest.
    pub(super) fn read(&mut self, name: &Text) -> Result<Vec<u8>, Unread> {
        let index = self
            .regular
            .binary_search_by(|file| file.name.cmp(name))
            .map_err(|_| Unread::Absent)?;
        self.read_at(index)
    }

    fn read_at(&mut self, index: usize) -> Result<Vec<u8>, Unread> {
        let file = &mut self.regular[index];
        let path = locale::encode(&file.name).map_err(|_| Unread::Absent)?;
        match read_regular(
            Some(self.directory.as_fd()),
            Path::new(&path),
            EVIDENCE_BYTES,
        ) {
            Ok(data) => {
                file.digest
                    .get_or_insert_with(|| Sha256::digest(&data).into());
                Ok(data)
            }
            Err(error) => {
                if !matches!(error, ReadError::Memory) {
                    file.refused = true;
                }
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
        let data = self.document_bytes(name, missing, reason)?;
        let levels = match name {
            "sweep-status.json" => 994usize.saturating_sub(self.frames.status),
            "findings.json" => 993usize.saturating_sub(self.frames.recorded),
            _ => DOCUMENT_LEVELS,
        };
        let value = parse_within(&data, levels).map_err(|error| unparsed(name, &error))?;
        let Value::Object(value) = value else {
            return Err(Verdict::new(
                INVALID,
                try_text!(name, " is not a JSON object")?,
            ));
        };
        self.objects.try_reserve(1)?;
        let kept = Rc::new(value);
        self.objects
            .insert(try_format(format_args!("{name}"))?, Rc::clone(&kept));
        Ok(kept)
    }

    fn document_bytes(
        &mut self,
        name: &str,
        missing: Code,
        reason: &Text,
    ) -> Result<Vec<u8>, Verdict> {
        match self.read(&try_text!(name)?) {
            Ok(data) => Ok(data),
            Err(Unread::Refused(error)) if !absent(&error) => {
                Err(refused(name, &error, self.descriptor()))
            }
            Err(_) => Err(Verdict::new(missing, reason.try_clone()?)),
        }
    }

    fn load_record(&mut self) -> Result<Record, Verdict> {
        Record::read(self.document_bytes("run.json", INCOMPLETE, &try_text!(NO_RECORD)?)?)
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
        let path = try_text!(name)?;
        let data = self.read(&path).map_err(|unread| match unread {
            Unread::Absent => unreadable(name, "FileNotFoundError", &path),
            Unread::Refused(error) => refused(name, &error, descriptor),
        })?;
        let Some(framed) = data
            .strip_suffix(b"\n")
            .or(data.is_empty().then_some(&[][..]))
        else {
            let words = try_text!("its last record has no line feed")?;
            return Err(unreadable(name, "ValueError", &words));
        };
        let blank = |frame: &&[u8]| frame.iter().all(|byte| b" \t\r\x0b\x0c".contains(byte));
        let frames = framed
            .split(|&byte| byte == b'\n')
            .filter(|frame| !blank(frame));
        let levels = match name {
            "history.jsonl" => 993usize.saturating_sub(self.frames.history),
            "suspects.jsonl" => 993usize.saturating_sub(self.frames.suspects),
            _ => LINE_LEVELS,
        };
        let mut records = Vec::new();
        for frame in frames {
            let record = parse_within(frame, levels).map_err(|error| unparsed(name, &error))?;
            fallible(|| records.try_reserve(1)).map_err(|_| fault("MemoryError: "))?;
            records.push(record);
        }
        self.lines.try_reserve(1)?;
        let kept = Rc::new(records);
        self.lines
            .insert(try_format(format_args!("{name}"))?, Rc::clone(&kept));
        Ok(kept)
    }

    /// `read_digests` maps each listed link to `null` and each file read so far to its digest, in code
    /// point order of the names.
    pub fn read_digests(&self) -> Object {
        let mut named: BTreeMap<&Text, Value> =
            self.links.iter().map(|name| (name, Value::Null)).collect();
        for file in &self.regular {
            if let Some(digest) = &file.digest {
                named.insert(&file.name, Value::String(Text::from(hex(digest))));
            }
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
    /// `digests` continues after `Unread::Absent` and returns on the first `Unread::Refused`. The
    /// text of a failed open ends with the quoted name of the file, the text of a failure on the
    /// opened file is the OS error text, and a file that became a directory gives
    /// the text of [`ReadError::raised`].
    pub fn digests(&mut self) -> Result<Object, ReadError> {
        let descriptor = self.descriptor();
        for index in 0..self.regular.len() {
            if self.regular[index].digest.is_some() || self.regular[index].refused {
                continue;
            }
            match self.read_at(index) {
                Err(Unread::Refused(ReadError::System(error))) => {
                    let named = words_of(&error, Some(&self.regular[index].name)).to_string();
                    return Err(ReadError::System(io::Error::new(error.kind(), named)));
                }
                Err(Unread::Refused(ReadError::Opened(error))) => {
                    let words = words_of(&error, None).to_string();
                    return Err(ReadError::Opened(io::Error::new(error.kind(), words)));
                }
                Err(Unread::Refused(error @ ReadError::Directory(_))) => {
                    let (_, words) = error.raised(&self.regular[index].name, descriptor);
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
        struct Outer<'a>(&'a mut Evidence, Record, Option<Option<Object>>);
        impl Drop for Outer<'_> {
            fn drop(&mut self) {
                std::mem::swap(&mut self.0.run, &mut self.1);
                if let Some(status) = self.2.take() {
                    self.0.status = status;
                }
            }
        }
        let run = std::mem::replace(&mut self.run, Record::View(run));
        let status = status.map(|given| self.status.replace(given));
        let outer = Outer(self, run, status);
        body(&mut *outer.0)
    }
}

#[cfg(test)]
#[path = "evidence_tests.rs"]
mod tests;
