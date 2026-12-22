//! [`input_lines`] maps each sizing worksheet input to the line where its entry starts.

use std::collections::BTreeMap;

use super::spans::members;
use crate::hit_gate::Refusal;
use crate::text::Text;

/// Each input's name with the 1-based line where its entry starts.
pub type Lines = BTreeMap<Text, u64>;

const MARK: char = '\u{feff}';

/// `input_lines` reads the last `inputs` member of the object in `data` and the last entry of each
/// input name. A line ends at a line feed, and a leading byte order mark belongs to line 1.
/// `input_lines` returns an empty map if UTF-8 decoding fails, either [`members`] call reports a
/// syntax error, or the top-level object lacks an `inputs` member.
///
/// # Errors
///
/// `input_lines` returns the refusal of either [`members`] call.
pub fn input_lines(data: &[u8]) -> Result<Lines, Refusal> {
    let Ok(text) = std::str::from_utf8(data) else {
        return Ok(Lines::new());
    };
    let text = text.strip_prefix(MARK).unwrap_or(text);
    let Some(top) = text.bytes().position(|byte| !b" \t\n\r".contains(&byte)) else {
        return Ok(Lines::new());
    };
    let Some(outer) = members(text, top)? else {
        return Ok(Lines::new());
    };
    let Some((_, inputs)) = outer.iter().rev().find(|(key, _)| *key == "inputs") else {
        return Ok(Lines::new());
    };
    let Some(entries) = members(text, inputs.start)? else {
        return Ok(Lines::new());
    };
    let mut lines = Lines::new();
    let (mut counted, mut feeds) = (0_usize, 0_u64);
    for (name, span) in entries {
        let more = text.as_bytes()[counted..span.start]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count();
        feeds = feeds.saturating_add(u64::try_from(more).unwrap_or(u64::MAX));
        counted = span.start;
        lines.insert(name, feeds.saturating_add(1));
    }
    Ok(lines)
}

#[cfg(test)]
#[path = "lines_tests.rs"]
mod tests;
