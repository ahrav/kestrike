//! [`crate_source`] reads one Rust file of a directory once: it resolves the path, requires the
//! resolved file under the resolved directory, opens it with `O_NOFOLLOW` and reads at most
//! [`SOURCE_BYTES`] of that descriptor as UTF-8.

use std::fs::File;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::fault::Fault;
use super::shared::{Unread, bounded_read, spelled};
use super::views::{Views, rust_views};
use crate::control_text::lexed;
use crate::json::Text;
use crate::text::text;

/// `crate_source` passes this byte limit to [`bounded_text`].
pub const SOURCE_BYTES: u64 = 8 << 20;

fn unreadable(path: &Path, reason: impl std::fmt::Display) -> Fault {
    Fault::new(
        "Unreadable",
        text!(spelled(path), " cannot be read: ", reason.to_string()),
    )
}

/// `bounded_text` returns the UTF-8 text of the file `path` names and the file's canonical path.
///
/// # Errors
///
/// `bounded_text` returns an `Unreadable` [`Fault`] whose reason is `<path> cannot be read:
/// <error>` when either canonical path cannot be read, when the file's canonical path stands
/// outside the canonical `under`, when the open fails, when [`bounded_read`] refuses the file or
/// fails, and when the bytes contain invalid UTF-8. A read buffer that finds no room
/// ([`Unread::NoRoom`]) is no `Unreadable` fault, which a caller may take as a word on the
/// file: `bounded_text` returns it as the fault of [`Fault::unread`], an `OSError` `<path>:
/// <n> more bytes do not fit in memory`.
pub fn bounded_text(path: &Path, under: &Path, limit: u64) -> Result<(String, PathBuf), Fault> {
    let system = |at: &Path, error: &std::io::Error| {
        unreadable(path, Fault::system(&spelled(at), error).reason())
    };
    let file = path.canonicalize().map_err(|error| system(path, &error))?;
    let root = under
        .canonicalize()
        .map_err(|error| system(under, &error))?;
    if !file.starts_with(&root) {
        let under = Text::from_os(spelled(under).as_os_str());
        return Err(unreadable(path, text!("it resolves outside ", under)));
    }
    let opened = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&file)
        .map_err(|error| system(&file, &error))?;
    let bytes = bounded_read(opened, limit).map_err(|unread| match unread {
        Unread::NoRoom(_) => Fault::unread(&spelled(path), &unread),
        unread => unreadable(path, unread),
    })?;
    let text = String::from_utf8(bytes).map_err(|error| unreadable(path, error.utf8_error()))?;
    Ok((text, file))
}

/// `Source` holds a Rust file's canonical path, its text and the [`Views`] of that text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub file: PathBuf,
    pub text: String,
    pub views: Views,
}

/// `crate_source` reads `path` through [`bounded_text`] with the `SOURCE_BYTES` limit, 8 MiB, removes
/// one leading U+FEFF and replaces each carriage return and line feed pair with a line feed, and
/// returns the text as [`lexed`] gives it, with the interpreter line blank, and with its
/// [`rust_views`]. Offsets of the views index the returned text.
///
/// # Errors
///
/// `crate_source` returns the [`Fault`] of [`bounded_text`], and an `Unreadable` [`Fault`] with
/// the words of [`lexed`] for a file it refuses and with the sentence of [`rust_views`] for a block
/// comment that never closes.
pub fn crate_source(path: &Path, under: &Path) -> Result<Source, Fault> {
    let (text, file) = bounded_text(path, under, SOURCE_BYTES)?;
    let text = text
        .strip_prefix('\u{feff}')
        .unwrap_or(&text)
        .replace("\r\n", "\n");
    let text = lexed(text, &file).map_err(|error| Fault::new("Unreadable", error.to_string()))?;
    let label = Text::from_os(file.as_os_str());
    let views = rust_views(&text, &label, false)
        .map_err(|crash| Fault::new("Unreadable", crash.sentence().clone()))?;
    Ok(Source { file, text, views })
}
