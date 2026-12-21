//! [`QuintDeclaration`] is the Quint lane's declaration, `verification/quint/expected.json`, as
//! one command reads it. The file is opened and parsed at the first call that asks for it, and
//! every later call takes that parse or that failure. So the catalog's lookup of the names a
//! Quint record may cite and the admission's check of the `blocked` mapping judge one version
//! of the file, whatever stands at its path by the time of the second. The file is the one the
//! Quint judge takes: a regular file that no link below the checkout's top leads to, parsed
//! with the judge's parser, which refuses an object that repeats a member. The pointer rule and
//! [`super::admit::quint_blocks`] read the file themselves, apart from this parse.

use std::cell::OnceCell;
use std::path::Path;

use super::checker::QUINT_DECLARATION;
use super::fault::Fault;
use super::shared::{Crash, NUMBER_BYTES, READ_LIMIT, read_opened, spelled, unopened, unreadable};
use super::walk::{self, Unopened};
use crate::json::{self, Text, UniqueError, Value};

/// `refused` is the parser's refusal on one line: each control character of its text stands
/// as its escape. The name of a repeated member is the file's own text and can hold a line
/// feed, and the crash that names it is one line of a command's standard error.
fn refused(refusal: UniqueError) -> String {
    let mut line = String::new();
    for here in refusal.to_string().chars() {
        if here.is_control() {
            line.extend(here.escape_default());
        } else {
            line.push(here);
        }
    }
    line
}

/// A read that gave no declaration: the crash that says why, and whether the walk found no
/// entry at the file or at a directory above it.
struct Unparsed {
    crash: Crash,
    absent: bool,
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
    /// whose refusal [`refused`] writes. A walk that finds no entry, at the file or at a
    /// directory above it, is an absent declaration. Every other failure is a declaration that
    /// stands and cannot be read, among them a link at a component, whether or not it resolves,
    /// a file where a directory stands, and an entry at the path that is no regular file.
    fn read(&self) -> &Result<Value, Unparsed> {
        self.read.get_or_init(|| {
            let path = spelled(&self.top.join(QUINT_DECLARATION));
            let stands = |crash| Unparsed {
                crash,
                absent: false,
            };
            let name = Path::new(QUINT_DECLARATION);
            let opened = walk::open(&spelled(self.top), name, false, &mut |_| {});
            let file = opened.map_err(|failed| match failed {
                Unopened::Linked(link) => {
                    let link = Text::from_os(link.as_os_str()).repr();
                    stands(unreadable(&path, &format!("{link} is a symbolic link")))
                }
                Unopened::Unnamed => stands(unreadable(&path, "it names no file")),
                Unopened::System(error) => Unparsed {
                    crash: unopened(&path, &error),
                    absent: error.raw_os_error() == Some(libc::ENOENT),
                },
                Unopened::Status(error) | Unopened::Reopened(error) => {
                    stands(unopened(&path, &error))
                }
            })?;
            let found = file
                .metadata()
                .map_err(|error| stands(unopened(&path, &error)))?;
            if !found.is_file() {
                return Err(stands(unreadable(&path, "it is no regular file")));
            }
            let parse = |text: &str| json::try_parse_unique(text).map(|read| read.map_err(refused));
            read_opened(file, &path, READ_LIMIT, NUMBER_BYTES, parse).map_err(stands)
        })
    }

    /// `value` is the parsed declaration.
    ///
    /// # Errors
    ///
    /// `value` returns the crash `unreadable <path>: <reason>`. A failed open, that of an
    /// absent file among them, and a regular file that cannot be read or parsed give the
    /// reason that [`super::shared::read_json`] gives, and an object that repeats a member
    /// gives `repeated member <name>`, the name's control characters as their escapes. For a
    /// link at a component below the checkout's top the reason is `<repr of the link's path
    /// below the top> is a symbolic link`, and for an entry at the path that is no regular
    /// file, a directory among them, `it is no regular file`.
    pub(super) fn value(&self) -> Result<&Value, Fault> {
        let read = self.read().as_ref();
        read.map_err(|unparsed| unparsed.crash.clone().into())
    }

    /// `standing` is the parsed declaration, and `None` for a checkout that holds none.
    ///
    /// # Errors
    ///
    /// `standing` returns the crash of [`Self::value`] for every failed read but a walk that
    /// finds no entry at the file or at a directory above it.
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
