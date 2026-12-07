//! A container or a named non-finite number at the depth limit ends the judgment
//! only if the reader reaches it before a syntax error.

use super::report::Output;
use crate::json::{self, Object, Value};
use crate::python;

const PYTHON_3_9_25_NESTING: usize = 994;

fn depth_candidate(bytes: &[u8]) -> Option<std::ops::Range<usize>> {
    let (mut depth, mut string, mut escape) = (0usize, false, false);
    for (offset, &byte) in bytes.iter().enumerate() {
        match byte {
            _ if escape => escape = false,
            b'\\' if string => escape = true,
            b'"' => string = !string,
            b'[' | b'{' if !string => {
                depth += 1;
                if depth == PYTHON_3_9_25_NESTING {
                    return Some(offset..offset + 1);
                }
            }
            b']' | b'}' if !string => depth = depth.saturating_sub(1),
            b'N' | b'I' | b'-' if !string && depth == PYTHON_3_9_25_NESTING - 1 => {
                let word: &[u8] = match byte {
                    b'N' => b"NaN",
                    b'I' => b"Infinity",
                    _ => b"-Infinity",
                };
                if bytes[offset..].starts_with(word) {
                    return Some(offset..offset + word.len());
                }
            }
            _ => (),
        }
    }
    None
}

pub(super) fn jobs(bytes: &[u8]) -> Result<Object, Output> {
    let text =
        str::from_utf8(bytes).map_err(|e| Output::crash(format!("UnicodeDecodeError: {e}")))?;
    let candidate = depth_candidate(bytes);
    let prefix = candidate.as_ref().map_or(text, |range| &text[..range.end]);
    let parsed = json::try_parse(prefix).map_err(Output::ended)?;
    let consumed = parsed
        .as_ref()
        .map_or_else(json::Error::offset, |_| prefix.len());
    if let Some(range) = candidate.filter(|range| range.end <= consumed) {
        return Err(Output::ended(format_args!(
            "nesting reaches {PYTHON_3_9_25_NESTING} at byte {}",
            range.start
        )));
    }
    match parsed {
        Ok(Value::Object(jobs)) => Ok(jobs),
        Ok(value) => Err(Output::crash(format!(
            "AttributeError: '{}' object has no attribute 'items'",
            python::type_name(&value)
        ))),
        Err(e) => Err(Output::crash(format!("JSONDecodeError: {e}"))),
    }
}
