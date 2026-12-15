//! The processor records of `/proc/cpuinfo`'s text and the features, family identity and model they
//! report. Splits and strips follow Python's whitespace rules in [`crate::text`]; a machine's identity
//! lines come from [`identity_lines`].

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::Read;
use std::num::NonZeroUsize;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::string::FromUtf8Error;

use crate::hardware_lane::{IDENTITY_LINES, identity_lines};
use crate::ownership::{Opened, open_regular};
use crate::paths;
use crate::text::{Text, is_space, newlines};

pub(crate) fn online() -> Option<NonZeroUsize> {
    // SAFETY: sysconf takes a constant name and touches no memory of the caller.
    let count = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
    NonZeroUsize::new(usize::try_from(count).ok()?)
}

/// The processor records of `text`, each a list of its keys and values in line order.
///
/// Blocks split where a line feed, a run of whitespace and a line feed meet. Each line of a block that
/// holds a colon gives a key, the stripped text before its first colon, and a value, the stripped text
/// after it; lines without a colon are skipped. A block that repeats a key, or that lacks `processor`
/// and holds `flags`, `Features` or an identity line of [`IDENTITY_LINES`], empties the whole result.
/// Every other block that holds `processor` is a record.
pub fn cpu_records(text: &Text) -> Vec<Vec<(Text, Text)>> {
    let codes: Vec<u32> = text.code_points().collect();
    let mut bounds = Vec::new();
    let (mut start, mut at) = (0, 0);
    while at < codes.len() {
        if codes[at] != 0x0a {
            at += 1;
            continue;
        }
        let run = codes[at + 1..]
            .iter()
            .take_while(|&&code| is_space(code))
            .count();
        match codes[at + 1..at + 1 + run]
            .iter()
            .rposition(|&code| code == 0x0a)
        {
            Some(last) => {
                bounds.push(start..at);
                start = at + 2 + last;
                at = start;
            }
            None => at += 1 + run,
        }
    }
    bounds.push(start..codes.len());
    let mut records = Vec::new();
    for bound in bounds {
        let block = Text::from_code_points(codes[bound].iter().copied())
            .expect("the code points of a text are at most U+10FFFF");
        let mut fields: Vec<(Text, Text)> = Vec::new();
        for line in block.splitlines() {
            if !line.as_bytes().contains(&b':') {
                continue;
            }
            let (key, value) = line.partition(b':');
            let key = key.strip();
            if fields.iter().any(|(held, _)| *held == key) {
                return Vec::new();
            }
            fields.push((key, value.strip()));
        }
        let named = |name: &str| fields.iter().any(|(key, _)| *key == name);
        if named("processor") {
            records.push(fields);
        } else if named("flags")
            || named("Features")
            || IDENTITY_LINES
                .iter()
                .any(|(_, lines)| lines.iter().any(|line| named(line)))
        {
            return Vec::new();
        }
    }
    records
}

/// The features that every processor record of `text` reports, in code point order. A record's
/// features are the words of its `flags` value, or of `Features` when `flags` is absent. The result is
/// empty when `text` holds no record or a record has neither key.
pub fn cpu_features(text: &Text) -> Vec<Text> {
    let mut shared: Option<BTreeSet<Text>> = None;
    for record in cpu_records(text) {
        let line = record
            .iter()
            .find(|(key, _)| *key == "flags")
            .or_else(|| record.iter().find(|(key, _)| *key == "Features"));
        let Some((_, line)) = line else {
            return Vec::new();
        };
        let words: BTreeSet<Text> = line.split().into_iter().collect();
        shared = Some(match shared {
            Some(held) => held.intersection(&words).cloned().collect(),
            None => words,
        });
    }
    shared.map_or_else(Vec::new, |words| words.into_iter().collect())
}

/// Each identity line of `machine` with the one value all processor records of `text` give it, in the
/// order of [`identity_lines`]. `None` when `machine` has no identity lines, `text` holds no record,
/// two records give different values, or a line is absent or empty.
pub fn cpu_identity(text: &Text, machine: &Text) -> Option<Vec<(&'static str, Text)>> {
    let names = identity_lines(machine);
    if names.is_empty() {
        return None;
    }
    let records = cpu_records(text);
    let (first, rest) = records.split_first()?;
    let mut identity = Vec::new();
    for name in names {
        let value = first
            .iter()
            .find(|(key, _)| *key == *name)
            .map(|(_, value)| value);
        let agreed = rest.iter().all(|record| {
            record
                .iter()
                .find(|(key, _)| *key == *name)
                .map(|(_, value)| value)
                == value
        });
        match value {
            Some(value) if agreed && !value.is_empty() => identity.push((*name, value.clone())),
            _ => return None,
        }
    }
    Some(identity)
}

/// When `text` is `None`, `cpu_model` reads `<proc>/cpuinfo` in its pure POSIX form as UTF-8 and
/// converts `\r\n` and `\r` to `\n`. The open follows links in nonblocking mode; a non-regular target,
/// a failed open and a failed read each give the empty text. The error is the file's invalid UTF-8.
pub fn cpu_model(
    text: Option<&Text>,
    proc: &Path,
    machine: &Text,
    processor: &Text,
) -> Result<Text, FromUtf8Error> {
    let read;
    let text = match text {
        Some(text) => text,
        None => {
            let pure = paths::pure_bytes(proc.join("cpuinfo").as_os_str().as_bytes());
            let mut bytes = Vec::new();
            let whole = match open_regular(Path::new(OsStr::from_bytes(&pure))) {
                Ok(Opened::File(mut file)) => file.read_to_end(&mut bytes).is_ok(),
                _ => false,
            };
            read = if whole {
                Text::from(newlines(String::from_utf8(bytes)?))
            } else {
                Text::new()
            };
            &read
        }
    };
    let records = cpu_records(text);
    let named = records.iter().find_map(|record| {
        record
            .iter()
            .find(|(key, value)| *key == "model name" && !value.is_empty())
    });
    if let Some((_, model)) = named {
        return Ok(model.clone());
    }
    if let Some(identity) = cpu_identity(text, machine) {
        let pairs: Vec<Text> = identity
            .iter()
            .map(|(name, value)| {
                let mut pair = Text::from(*name);
                pair.push_str(" ");
                pair.push_text(value);
                pair
            })
            .collect();
        return Ok(Text::join(", ", &pairs));
    }
    Ok(if processor.is_empty() {
        Text::from("unknown")
    } else {
        processor.clone()
    })
}

#[cfg(test)]
#[path = "cpuinfo_tests.rs"]
mod tests;
