//! The exceptions file names the paths whose rise a range may hold: a JSON array of entries, each
//! an object whose members are those of [`MEMBERS`], each a text.

use std::collections::BTreeSet;

use crate::json::{self, Value};

/// The exceptions file's path, from the top of the tree.
pub const EXCEPTIONS: &str = "verification/python-exceptions.json";

/// The members of an entry: the file's path from the top of the tree, the reason in one sentence,
/// the heading of the entry of `docs/DECISIONS.md` that rules it, the issue that tracks the
/// file's deletion, and the date by which the file leaves, as `YYYY-MM-DD`.
pub const MEMBERS: [&str; 5] = ["path", "reason", "decision", "issue", "leaves"];

/// `date` tells whether `text` is a day of the Gregorian calendar as `YYYY-MM-DD`.
fn date(text: &str) -> bool {
    let digits = |from: usize| text.get(from..from + 2)?.parse::<u32>().ok();
    let plain = text.bytes().enumerate().all(|(at, byte)| match at {
        4 | 7 => byte == b'-',
        _ => byte.is_ascii_digit(),
    });
    let (true, 10, Some(century), Some(year), Some(month), Some(day)) = (
        plain,
        text.len(),
        digits(0),
        digits(2),
        digits(5),
        digits(8),
    ) else {
        return false;
    };
    let leap = year % 4 == 0 && (year != 0 || century % 4 == 0);
    let days = match month {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    (1..=days).contains(&day)
}

/// `named` returns the paths that the entries of the file's bytes `held` name.
///
/// # Errors
///
/// `named` returns the reason, to follow the file's name, for bytes that are no UTF-8, no JSON
/// or JSON with a repeated key, for a document that is no array, and for an entry that is no
/// object, holds another member than [`MEMBERS`], lacks one, holds one that is no text or a
/// blank text, names a path with an empty, `.` or `..` component, names the path of an earlier
/// entry, or holds a date of another form or a day the calendar lacks.
pub fn named(held: &[u8]) -> Result<BTreeSet<Vec<u8>>, String> {
    let text = std::str::from_utf8(held).map_err(|error| format!("is no UTF-8: {error}"))?;
    let read = json::parse_unique(text).map_err(|error| format!("is no JSON: {error}"))?;
    let Value::Array(entries) = read else {
        return Err("is no array of entries".to_owned());
    };
    let mut paths = BTreeSet::new();
    for (at, entry) in entries.iter().enumerate() {
        let refused = |fault: &str| Err(format!("entry {at} {fault}"));
        let Value::Object(members) = entry else {
            return refused("is no object");
        };
        let mut texts = Vec::new();
        for name in MEMBERS {
            let text = match members.get(name) {
                Some(Value::String(text)) => text.to_str(),
                _ => None,
            };
            match text.filter(|text| !text.trim().is_empty()) {
                Some(text) => texts.push(text),
                None => return refused(&format!("holds no text as its member {name}")),
            }
        }
        let [path, _, _, _, leaves] = texts[..] else {
            return refused("lacks a member");
        };
        if members.len() != MEMBERS.len() {
            return refused("holds a member that an entry does not have");
        }
        if path.split('/').any(|part| matches!(part, "" | "." | "..")) {
            return refused("names no path from the top of the tree");
        }
        if !date(leaves) {
            return refused("holds no day of the calendar as YYYY-MM-DD in its member leaves");
        }
        if !paths.insert(path.as_bytes().to_vec()) {
            return refused("names the path of an earlier entry");
        }
    }
    Ok(paths)
}
