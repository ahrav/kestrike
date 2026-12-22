//! [`input_lines`] maps each sizing worksheet input to the line where its entry starts.

use std::collections::BTreeMap;

use crate::json::{self, Unfit};
use crate::text::Text;

/// Each input's name with the 1-based line where its entry starts.
pub type Lines = BTreeMap<Text, u64>;

const MARK: char = '\u{feff}';

/// `input_lines` reads the last `inputs` member of the object in `data` and the last entry of each
/// input name. A line ends at a line feed, and a leading byte order mark belongs to line 1.
/// `input_lines` returns an empty map if UTF-8 decoding fails, either `json::try_member_spans` call
/// reports a syntax error, or the top-level object lacks an `inputs` member.
///
/// # Errors
///
/// `input_lines` returns the [`Unfit`] of either `json::try_member_spans` call.
pub fn input_lines(data: &[u8]) -> Result<Lines, Unfit> {
    let Ok(text) = std::str::from_utf8(data) else {
        return Ok(Lines::new());
    };
    let text = text.strip_prefix(MARK).unwrap_or(text);
    let Some(top) = text.bytes().position(|byte| !b" \t\n\r".contains(&byte)) else {
        return Ok(Lines::new());
    };
    let Ok(members) = json::try_member_spans(text, top)? else {
        return Ok(Lines::new());
    };
    let Some((_, inputs)) = members.iter().rev().find(|(key, _)| *key == "inputs") else {
        return Ok(Lines::new());
    };
    let Ok(entries) = json::try_member_spans(text, inputs.start)? else {
        return Ok(Lines::new());
    };
    let mut lines = Lines::new();
    for (name, span) in entries {
        let feeds = text.as_bytes()[..span.start]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count();
        let line = u64::try_from(feeds).map_or(u64::MAX, |feeds| feeds.saturating_add(1));
        lines.insert(name, line);
    }
    Ok(lines)
}

#[cfg(test)]
#[path = "lines_tests.rs"]
mod tests;
