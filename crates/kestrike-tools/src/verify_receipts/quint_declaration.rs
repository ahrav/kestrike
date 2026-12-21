//! [`QuintDeclaration`] is the Quint lane's declaration, `verification/quint/expected.json`, as
//! one command reads it. The file is opened and parsed at the first call that asks for it, and
//! every later call takes that parse or that failure. So the catalog's lookup of the names a
//! Quint record may cite and the admission's check of the `blocked` mapping judge one version
//! of the file, whatever stands at its path by the time of the second. The parse is the Quint
//! judge's, which refuses an object that repeats a member.

use std::cell::OnceCell;
use std::fs::File;
use std::path::Path;

use super::fault::Fault;
use super::shared::{Crash, NUMBER_BYTES, READ_LIMIT, read_opened, spelled, unopened};
use crate::json::{self, Unfit, Value};
use crate::ownership::ignored;

/// The declaration's path below a checkout's top.
pub(super) const QUINT: &str = "verification/quint/expected.json";

/// A read that gave no declaration: the crash that says why, and whether the open found no
/// file at the path.
struct Unread {
    crash: Crash,
    absent: bool,
}

/// The Quint declaration of the checkout at `top`, read at most once.
pub(super) struct QuintDeclaration<'a> {
    top: &'a Path,
    read: OnceCell<Result<Value, Unread>>,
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
    /// [`json::try_parse_unique`]. A path that is absent by [`ignored`], the errors for which a
    /// status of the path finds no file, is an absent declaration.
    fn read(&self) -> &Result<Value, Unread> {
        self.read.get_or_init(|| {
            let path = spelled(&self.top.join(QUINT));
            let file = File::open(&path).map_err(|error| Unread {
                crash: unopened(&path, &error),
                absent: ignored(&error),
            })?;
            let read = read_opened(file, &path, READ_LIMIT, NUMBER_BYTES, unique);
            read.map_err(|crash| Unread {
                crash,
                absent: false,
            })
        })
    }

    /// `value` is the parsed declaration.
    ///
    /// # Errors
    ///
    /// `value` returns the crash `unreadable <path>: <reason>` of
    /// [`super::shared::read_json`] for a file that cannot be opened, an absent one among
    /// them, or read, and for a text that is no JSON value. For an object that repeats a
    /// member the reason is `repeated member <name>`.
    pub(super) fn value(&self) -> Result<&Value, Fault> {
        let read = self.read().as_ref();
        read.map_err(|unread| unread.crash.clone().into())
    }

    /// `standing` is the parsed declaration, and `None` for a checkout that holds none.
    ///
    /// # Errors
    ///
    /// `standing` returns the crash of [`Self::value`] for a declaration that stands and gives
    /// no value.
    pub(super) fn standing(&self) -> Result<Option<&Value>, Fault> {
        match self.read() {
            Ok(value) => Ok(Some(value)),
            Err(unread) if unread.absent => Ok(None),
            Err(unread) => Err(unread.crash.clone().into()),
        }
    }
}

/// `unique` parses `text` as the Quint judge parses the declaration: one JSON value in which
/// no object repeats a member, or the parser's words for the text it refuses.
fn unique(text: &str) -> Result<Result<Value, String>, Unfit> {
    Ok(json::try_parse_unique(text)?.map_err(|refused| refused.to_string()))
}

#[cfg(test)]
#[path = "quint_declaration_tests.rs"]
mod tests;
