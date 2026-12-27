use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::ops::Range;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::WORKSHEET;
use super::spans::members;
use crate::hit_gate::{Form, Refusal, read_open};
use crate::json::{self, Object, Value};
use crate::plants::files::strerror;
use crate::python::hexdigest;
use crate::text::{Text, text};
use crate::verify_receipts::{Link, open_nowait};

/// The acceptance record's path under the checkout's top.
pub const ACCEPTANCE: &str = "verification/measurement/acceptance.json";

/// The readiness record's path under the checkout's top.
pub const READINESS: &str = "verification/readiness/failover.json";

const MARK: &str = "\u{feff}";

struct Record {
    text: String,
    pin: Range<usize>,
}

impl Record {
    fn read(
        top: &Path,
        path: &'static str,
        what: &'static str,
        owner: &str,
        pin: &str,
    ) -> Result<Option<Self>, Refusal> {
        let place = top.join(path);
        let named = Text::from(what);
        let file = match open_nowait(&place, Link::Followed) {
            Ok(file) => file,
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    && fs::symlink_metadata(&place)
                        .is_err_and(|lookup| lookup.kind() == io::ErrorKind::NotFound) =>
            {
                return Ok(None);
            }
            Err(error) => {
                return Err(Refusal::refused(text!(
                    what,
                    " ",
                    path,
                    " is unreadable: ",
                    error.to_string()
                )));
            }
        };
        let data = read_open(file, &place, Form::Text, &named, None)?;
        let unpinned = || {
            Refusal::refused(text!(
                what,
                " ",
                path,
                " holds ",
                owner,
                ".",
                pin,
                " other than once"
            ))
        };
        let text = String::from_utf8(data).map_err(|_| unpinned())?;
        let document = text.strip_prefix(MARK).unwrap_or(&text);
        if json::try_parse_unique(document)?.is_err() {
            return Err(unpinned());
        }
        let pin = span(&text, owner, pin)?.ok_or_else(unpinned)?;
        Ok(Some(Self { text, pin }))
    }

    fn held(&self) -> &str {
        &self.text[self.pin.clone()]
    }

    fn rewritten(&self, value: &str) -> Result<String, Refusal> {
        let mut text = String::new();
        text.try_reserve_exact(self.text.len().saturating_add(value.len()))
            .map_err(|_| Refusal::unfit())?;
        text.push_str(&self.text[..self.pin.start]);
        text.push_str(value);
        text.push_str(&self.text[self.pin.end..]);
        Ok(text)
    }
}

fn once(members: &[(Text, Range<usize>)], key: &str) -> Option<Range<usize>> {
    let mut found = members.iter().filter(|(name, _)| *name == key);
    match (found.next(), found.next()) {
        (Some((_, span)), None) => Some(span.clone()),
        _ => None,
    }
}

fn span(text: &str, owner: &str, pin: &str) -> Result<Option<Range<usize>>, Refusal> {
    let skipped = if text.starts_with(MARK) {
        MARK.len()
    } else {
        0
    };
    let Some(top) = text.as_bytes()[skipped..]
        .iter()
        .position(|byte| !b" \t\n\r".contains(byte))
        .map(|at| at + skipped)
    else {
        return Ok(None);
    };
    let Some(outer) = members(text, top)? else {
        return Ok(None);
    };
    let Some(owners) = once(&outer, owner) else {
        return Ok(None);
    };
    drop(outer);
    Ok(members(text, owners.start)?.and_then(|inner| once(&inner, pin)))
}

fn quoted(digest: &str) -> String {
    format!("\"{digest}\"")
}

fn named(record: &str, member: &str, sha256: &str) -> Value {
    let mut pin = Object::new();
    for (key, value) in [("record", record), ("member", member), ("sha256", sha256)] {
        pin.insert(key, Value::String(Text::from(value)));
    }
    Value::Object(pin)
}

/// `given` labels `file` in error messages. `pinned` returns `Ok(true)` when `file` and
/// `top.join(WORKSHEET)` have the same device and inode.
/// `pinned` returns `Ok(false)` when the device or inode differs, or when metadata lookup for
/// `top.join(WORKSHEET)` returns `NotFound` or `NotADirectory`.
///
/// # Errors
///
/// `pinned` returns a fault when the status of `file` cannot be read, and a refusal when metadata
/// lookup for `top.join(WORKSHEET)` returns any other error.
pub fn pinned(file: &File, given: &Path, top: &Path) -> Result<bool, Refusal> {
    let shown = |path: &Path| Text::from_os(path.as_os_str()).repr();
    let checked = file.metadata().map_err(|error| {
        Refusal::fault(text!(
            "sizing worksheet ",
            shown(given),
            " has no status to read: ",
            strerror(&error)
        ))
    })?;
    let place = top.join(WORKSHEET);
    match std::fs::metadata(&place) {
        Ok(held) => Ok((held.dev(), held.ino()) == (checked.dev(), checked.ino())),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(Refusal::refused(text!(
            "sizing worksheet ",
            shown(&place),
            " is unreadable: ",
            strerror(&error)
        ))),
    }
}

pub fn staged(source: &OsStr, worksheet_sha256: &str) -> Value {
    let mut staged = Object::new();
    staged.insert("worksheet", Value::String(Text::from_os(source)));
    staged.insert("sha256", Value::String(Text::from(worksheet_sha256)));
    Value::Object(staged)
}

pub fn moved(top: &Path, worksheet_sha256: &str) -> Result<Vec<Value>, Refusal> {
    let mut pins = Vec::new();
    let acceptance = Record::read(top, ACCEPTANCE, "acceptance record", "records", "sizing")?;
    let readiness = Record::read(
        top,
        READINESS,
        "readiness record",
        "pins",
        "acceptance_sha256",
    )?;
    let Some(acceptance) = acceptance else {
        return Ok(pins);
    };
    let wanted = quoted(worksheet_sha256);
    let text = if acceptance.held() == wanted {
        acceptance.text
    } else {
        pins.push(named(ACCEPTANCE, "records.sizing", worksheet_sha256));
        acceptance.rewritten(&wanted)?
    };
    let Some(readiness) = readiness else {
        return Ok(pins);
    };
    let digest = hexdigest(text.as_bytes());
    if readiness.held() != quoted(&digest) {
        pins.push(named(READINESS, "pins.acceptance_sha256", &digest));
    }
    Ok(pins)
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
