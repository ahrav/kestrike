//! [`input_lines`] maps each sizing worksheet input to the line where its entry starts.

use std::collections::BTreeMap;

use crate::json;
use crate::text::Text;

/// Each input's name with the 1-based line where its entry starts.
pub type Lines = BTreeMap<Text, u64>;

const MARK: char = '\u{feff}';

/// `input_lines` reads the last `inputs` member of the object in `data` and the last entry of each
/// input name. A line ends at a line feed, and a leading byte order mark belongs to line 1.
/// `input_lines` returns an empty map if UTF-8 decoding fails, either `json::member_spans` call
/// fails, or the top-level object lacks an `inputs` member.
pub fn input_lines(data: &[u8]) -> Lines {
    placed(data).unwrap_or_default()
}

fn placed(data: &[u8]) -> Option<Lines> {
    let text = std::str::from_utf8(data).ok()?;
    let text = text.strip_prefix(MARK).unwrap_or(text);
    let top = text.bytes().position(|byte| !b" \t\n\r".contains(&byte))?;
    let members = json::member_spans(text, top).ok()?;
    let (_, inputs) = members.iter().rev().find(|(key, _)| *key == "inputs")?;
    let mut lines = Lines::new();
    for (name, span) in json::member_spans(text, inputs.start).ok()? {
        let feeds = text.as_bytes()[..span.start]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count();
        let line = u64::try_from(feeds).map_or(u64::MAX, |feeds| feeds.saturating_add(1));
        lines.insert(name, line);
    }
    Some(lines)
}

#[cfg(test)]
#[path = "lines_tests.rs"]
mod tests;
