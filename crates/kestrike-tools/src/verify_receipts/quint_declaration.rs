//! [`QuintDeclaration`] is the Quint lane's declaration, `verification/quint/expected.json`, as
//! one command reads it. The file is opened and parsed at the first call that asks for it, and
//! every later call takes that parse or that failure. So the catalog's lookup of the names a
//! Quint record may cite and the admission's check of the `blocked` mapping judge one version
//! of the file, whatever stands at its path by the time of the second. The file is the one the
//! Quint judge takes: a regular file that no link below the checkout's top leads to, parsed
//! with the judge's parser, which refuses an object that repeats a member. Other reads of the
//! same file stand apart from this parse, each with an open and a parse of its own: the pointer
//! rule's; those of [`super::admit::quint_blocks`] and [`super::admit::quint_withheld`], which
//! `aggregate`, `credit` and `row` make by the file's path; and, in an aggregate of a heavy
//! event, that of `lane_domains`, which takes the lane's tests less the blocked ones. All but
//! the pointer rule's read the file with [`super::shared::read_json`], which follows each link
//! of the file's path and keeps the last value of a repeated member.

use std::cell::OnceCell;
use std::path::Path;

use super::checker::QUINT_DECLARATION;
use super::fault::Fault;
use super::shared::{Crash, NUMBER_BYTES, READ_LIMIT, read_opened, spelled, unopened, unreadable};
use super::walk::{self, Unopened};
use crate::json::{self, Text, UniqueError, Value};
use crate::text::push_repr;

/// `refused` is the parser's refusal as the reason of a crash. The name of a repeated member
/// is the file's own text, so each of its code points is written as [`crate::text::Text::repr`]
/// writes it inside the quotes: a backslash, a tab, a line feed and a carriage return as their
/// backslash escapes, and each nonprintable code point, the line and paragraph separators and
/// the format characters among them, as `\xXX`, `\uXXXX` or `\UXXXXXXXX`. So the name adds no
/// line end to the crash, and two names that differ are written differently. A refusal of the
/// syntax holds no text of the file and is the parser's own sentence.
fn refused(refusal: UniqueError) -> String {
    match refusal {
        UniqueError::Repeated(name, _) => {
            let mut reason = String::from("repeated member ");
            for code in name.code_points() {
                push_repr(code, &mut reason);
            }
            reason
        }
        UniqueError::Syntax(error) => error.to_string(),
    }
}

/// A read that gave no declaration: the crash that says why, and whether the declaration is
/// absent by the rule of [`unwalked`].
struct Unparsed {
    crash: Crash,
    absent: bool,
}

/// `stood` is the read of a declaration that is not absent and cannot be read, with `crash` as
/// its fault.
fn stood(crash: Crash) -> Unparsed {
    Unparsed {
        crash,
        absent: false,
    }
}

/// `unwalked` is the read that a failed walk to the declaration at `path` gives. The walk's own
/// lookup that ends in `ENOENT` is the one absent declaration: no entry at the file, at a
/// directory above it or at the checkout's top. Every other end is a declaration that stands
/// and cannot be read: a link at a component, a name the walk refuses, another error of the
/// lookup, and a failed status call or reopen of an entry the walk had found, also where that
/// error is `ENOENT`.
fn unwalked(path: &Path, failed: Unopened) -> Unparsed {
    match failed {
        Unopened::Linked(link) => {
            let link = Text::from_os(link.as_os_str()).repr();
            stood(unreadable(path, &format!("{link} is a symbolic link")))
        }
        Unopened::Unnamed => stood(unreadable(path, "it names no file")),
        Unopened::System(error) => Unparsed {
            crash: unopened(path, &error),
            absent: error.raw_os_error() == Some(libc::ENOENT),
        },
        Unopened::Status(error) | Unopened::Reopened(error) => stood(unopened(path, &error)),
    }
}

/// The Quint declaration of the checkout at `top`, read at most once.
pub(super) struct QuintDeclaration<'a> {
    top: &'a Path,
    read: OnceCell<Result<Value, Unparsed>>,
}

impl<'a> QuintDeclaration<'a> {
    pub(super) fn new(top: &'a Path) -> Self {
        Self {
            top,
            read: OnceCell::new(),
        }
    }

    /// `read` is the one read of the file. The first call opens each component of the path
    /// below the checkout's top through [`walk::open`], which follows no link there, reads the
    /// regular file it reaches under the limits of [`super::shared::read_json`] and parses it
    /// with [`json::try_parse_unique`], the parser the Quint judge reads the declaration with,
    /// whose refusal [`refused`] writes. A walk that fails gives the read of [`unwalked`]: a
    /// lookup that finds no entry is an absent declaration, and every other failure is a
    /// declaration that stands and cannot be read, among them a link at a component, whether
    /// or not it resolves, and a file where a directory stands. So is an entry at the path
    /// that is no regular file.
    fn read(&self) -> &Result<Value, Unparsed> {
        self.read.get_or_init(|| {
            let path = spelled(&self.top.join(QUINT_DECLARATION));
            let name = Path::new(QUINT_DECLARATION);
            let opened = walk::open(&spelled(self.top), name, false, &mut |_| {});
            let file = opened.map_err(|failed| unwalked(&path, failed))?;
            let found = file
                .metadata()
                .map_err(|error| unwalked(&path, Unopened::Status(error)))?;
            if !found.is_file() {
                return Err(stood(unreadable(&path, "it is no regular file")));
            }
            let parse = |text: &str| json::try_parse_unique(text).map(|read| read.map_err(refused));
            read_opened(file, &path, READ_LIMIT, NUMBER_BYTES, parse).map_err(stood)
        })
    }

    /// `value` is the parsed declaration.
    ///
    /// # Errors
    ///
    /// `value` returns the crash `unreadable <path>: <reason>`. A failed open, that of an
    /// absent file among them, and a regular file that cannot be read or parsed give the
    /// reason that [`super::shared::read_json`] gives, and an object that repeats a member
    /// gives `repeated member <name>`, the name written as [`refused`] writes it. For a
    /// link at a component below the checkout's top the reason is `<repr of the link's path
    /// below the top> is a symbolic link`, and for an entry at the path that is no regular
    /// file, a directory among them, `it is no regular file`. A status call on an entry the
    /// walk reached, or the reopen for data of the regular file it holds, that fails gives its
    /// error in the form of a failed open; on Linux the reopen goes through the thread's
    /// descriptor directory under `/proc`, and where it refuses that directory or the entry it
    /// reopens there, the refusal's words stand in the place of the system's error.
    pub(super) fn value(&self) -> Result<&Value, Fault> {
        let read = self.read().as_ref();
        read.map_err(|unparsed| unparsed.crash.clone().into())
    }

    /// `standing` is the parsed declaration, and `None` for a checkout that holds none.
    ///
    /// # Errors
    ///
    /// `standing` returns the crash of [`Self::value`] for every failed read but the absent
    /// declaration of [`unwalked`].
    pub(super) fn standing(&self) -> Result<Option<&Value>, Fault> {
        match self.read() {
            Ok(value) => Ok(Some(value)),
            Err(unparsed) if unparsed.absent => Ok(None),
            Err(unparsed) => Err(unparsed.crash.clone().into()),
        }
    }
}

#[cfg(test)]
#[path = "quint_declaration_tests.rs"]
mod tests;
