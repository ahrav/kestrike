//! [`QuintDeclaration`] is the Quint lane's declaration, `verification/quint/expected.json`, as
//! one command reads it. The file is opened and parsed at the first call that asks for it, and
//! every later call takes that parse or that failure. So the catalog's lookup of the names a
//! Quint record may cite and the admission's check of the `blocked` mapping judge one version
//! of the file, whatever stands at its path by the time of the second. The parse is the Quint
//! judge's, which refuses an object that repeats a member. Three reads of the same file stand
//! apart from this parse: the pointer rule's; that of [`super::admit::quint_blocks`] and
//! [`super::admit::quint_withheld`], which `aggregate`, `credit` and `row` make by the file's
//! path; and, in an aggregate of a heavy event, that of `lane_domains`, which takes the lane's
//! tests less the blocked ones. The last two read the file with
//! [`super::shared::read_json`], which keeps the last value of a repeated member.

use std::cell::OnceCell;
use std::fs::File;
use std::path::Path;

use super::checker::QUINT_DECLARATION;
use super::fault::Fault;
use super::shared::{Crash, NUMBER_BYTES, READ_LIMIT, read_opened, spelled, unopened};
use crate::json::{self, UniqueError, Value};
use crate::ownership::ignored;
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

/// A read that gave no declaration: the crash that says why, and whether the open found no
/// file at the path.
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

    /// `read` is the one read of the file: the first call opens the path with its links
    /// followed, reads it under the limits of [`super::shared::read_json`] and parses it with
    /// [`json::try_parse_unique`], the parser the Quint judge reads the declaration with, whose
    /// refusal [`refused`] writes. A path that is absent by [`ignored`], the errors for which a
    /// status of the path finds no file, is an absent declaration.
    fn read(&self) -> &Result<Value, Unparsed> {
        self.read.get_or_init(|| {
            let path = spelled(&self.top.join(QUINT_DECLARATION));
            let file = File::open(&path).map_err(|error| Unparsed {
                crash: unopened(&path, &error),
                absent: ignored(&error),
            })?;
            let parse = |text: &str| json::try_parse_unique(text).map(|read| read.map_err(refused));
            read_opened(file, &path, READ_LIMIT, NUMBER_BYTES, parse).map_err(|crash| Unparsed {
                crash,
                absent: false,
            })
        })
    }

    /// `value` is the parsed declaration.
    ///
    /// # Errors
    ///
    /// `value` returns each crash of [`super::shared::read_json`], `unreadable <path>:
    /// <reason>`, that of a failed open of an absent file among them, with the reason
    /// `repeated member <name>` for an object that repeats a member, the name written as
    /// [`refused`] writes it.
    pub(super) fn value(&self) -> Result<&Value, Fault> {
        let read = self.read().as_ref();
        read.map_err(|unparsed| unparsed.crash.clone().into())
    }

    /// `standing` is the parsed declaration, and `None` for a checkout that holds none.
    ///
    /// # Errors
    ///
    /// `standing` returns the crash of [`Self::value`] for every failed read but an open that
    /// fails with an error of [`ignored`].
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
