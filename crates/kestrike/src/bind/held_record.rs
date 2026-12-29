//! The held-memory record is the entry [`HELD_RECORD_NAME`] of an owner's state directory. The record lists
//! the hugepage files backing each recorded start's device memory.

use std::ffi::OsStr;
use std::fs::File;
use std::io;

use super::binder::formed_boot_id;
use super::canonical_number;
use super::lock::OwnerLock;
use super::mappings::{Family, Mappings, sweep};

pub const HELD_RECORD_NAME: &str = "held-memory";

const HEAD: &str = "kestrike-held-memory 1";

const END: &str = "end\n";

const READ_BYTES: u64 = 1 << 16;

/// `number` names the start's directory under the owner's directory in the pool. `functions` lists the PCI
/// address of each device function the start opens. `card` is the network card's PCI address. `files` lists
/// each file of the directory with its length in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldEntry {
    pub number: u64,
    pub functions: Vec<String>,
    pub serial: String,
    pub card: Option<String>,
    pub files: Vec<(String, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldRecord {
    pub boot: String,
    pub entries: Vec<HeldEntry>,
}

fn word(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_graphic())
}

fn phrase(text: &str) -> bool {
    let printable = (text.bytes()).all(|byte| byte == b' ' || byte.is_ascii_graphic());
    !text.is_empty() && printable && !text.starts_with(' ') && !text.ends_with(' ')
}

fn file_name(text: &str) -> bool {
    phrase(text) && !text.contains('/') && text != "." && text != ".."
}

fn distinct<T: PartialEq>(items: &[T]) -> bool {
    (items.iter().enumerate()).all(|(at, item)| !items[..at].contains(item))
}

impl HeldEntry {
    fn formed(&self) -> bool {
        let names: Vec<&str> = self.files.iter().map(|(name, _)| name.as_str()).collect();
        !self.functions.is_empty()
            && self.functions.iter().all(|function| word(function))
            && distinct(&self.functions)
            && phrase(&self.serial)
            && self.card.as_deref().is_none_or(word)
            && !names.is_empty()
            && names.iter().all(|name| file_name(name))
            && distinct(&names)
    }
}

impl HeldRecord {
    fn formed(&self) -> bool {
        let numbers: Vec<u64> = self.entries.iter().map(|entry| entry.number).collect();
        formed_boot_id(&self.boot)
            && distinct(&numbers)
            && self.entries.iter().all(HeldEntry::formed)
    }

    #[must_use]
    pub fn encode(&self) -> Option<String> {
        if !self.formed() {
            return None;
        }
        let mut text = format!("{HEAD}\nboot {}\n", self.boot);
        for entry in &self.entries {
            text.push_str(&format!("start {}\n", entry.number));
            for function in &entry.functions {
                text.push_str(&format!("function {function}\n"));
            }
            text.push_str(&format!("serial {}\n", entry.serial));
            if let Some(card) = &entry.card {
                text.push_str(&format!("card {card}\n"));
            }
            for (name, bytes) in &entry.files {
                text.push_str(&format!("file {bytes} {name}\n"));
            }
        }
        text.push_str(END);
        Some(text)
    }

    #[must_use]
    pub fn decode(text: &str) -> Option<Self> {
        let mut lines = text.strip_suffix(END)?.lines();
        if lines.next()? != HEAD {
            return None;
        }
        let boot = lines.next()?.strip_prefix("boot ")?.to_owned();
        let mut entries: Vec<HeldEntry> = Vec::new();
        for line in lines {
            let (key, value) = line.split_once(' ')?;
            if key == "start" {
                entries.push(HeldEntry {
                    number: canonical_number(value.as_bytes())?,
                    functions: Vec::new(),
                    serial: String::new(),
                    card: None,
                    files: Vec::new(),
                });
                continue;
            }
            let entry = entries.last_mut()?;
            match key {
                "function" => entry.functions.push(value.to_owned()),
                "serial" => entry.serial = value.to_owned(),
                "card" => entry.card = Some(value.to_owned()),
                "file" => {
                    let (bytes, name) = value.split_once(' ')?;
                    let bytes = canonical_number(bytes.as_bytes())?;
                    entry.files.push((name.to_owned(), bytes));
                }
                _ => return None,
            }
        }
        let record = Self { boot, entries };
        (record.encode().as_deref() == Some(text)).then_some(record)
    }
}

fn name() -> &'static OsStr {
    OsStr::new(HELD_RECORD_NAME)
}

fn read(file: &File) -> io::Result<Option<HeldRecord>> {
    let bytes = Mappings::read_opened(file, READ_BYTES, |_| true)?;
    Ok(std::str::from_utf8(&bytes)
        .ok()
        .and_then(HeldRecord::decode))
}

const FAMILY: Family<'static> = Family {
    names: &|name| name == HELD_RECORD_NAME.as_bytes(),
    bound: READ_BYTES,
    whole: &|_, file| read(file).map(|record| record.is_some()),
};

impl OwnerLock {
    /// `held_record` returns `Ok(None)` when opening the record yields `NotFound`.
    ///
    /// # Errors
    ///
    /// `held_record` returns `InvalidData` when `read` yields `Ok(None)`. It propagates read errors and open errors
    /// other than `NotFound`.
    pub fn held_record(&self) -> io::Result<Option<HeldRecord>> {
        let file = match self.directory().regular(name(), false) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        read(&file)?
            .map(Some)
            .ok_or_else(|| io::ErrorKind::InvalidData.into())
    }

    /// # Errors
    ///
    /// `write_held_record` returns `InvalidInput` when `encode` yields `None` or the text exceeds `READ_BYTES`. It
    /// propagates write errors.
    pub fn write_held_record(&self, record: &HeldRecord) -> io::Result<()> {
        let text = record
            .encode()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let long = u64::try_from(text.len()).unwrap_or(u64::MAX);
        if long > READ_BYTES {
            let bound = format!(
                "the held-memory record is {long} bytes long, and its reader takes {READ_BYTES}"
            );
            return Err(io::Error::new(io::ErrorKind::InvalidInput, bound));
        }
        let _kept = sweep(self.directory(), &[FAMILY]);
        Mappings::write_private_in(self.directory(), name(), text.as_bytes())
    }

    pub fn remove_held_record(&self) -> io::Result<()> {
        Mappings::remove_in(self.directory(), name())
    }
}

#[cfg(test)]
#[path = "held_record_tests.rs"]
mod tests;
