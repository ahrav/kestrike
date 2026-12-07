//! Only delimiters before the first JSON error count toward the nesting limit.

use super::report::Output;
use crate::json::{self, Object, Value};
use crate::python;

const PYTHON_3_9_25_NESTING: usize = 994;

fn nesting_limit(bytes: &[u8]) -> Option<usize> {
    let (mut depth, mut string, mut escape) = (0usize, false, false);
    for (offset, &byte) in bytes.iter().enumerate() {
        match byte {
            _ if escape => escape = false,
            b'\\' if string => escape = true,
            b'"' => string = !string,
            b'[' | b'{' if !string => {
                depth += 1;
                if depth == PYTHON_3_9_25_NESTING {
                    return Some(offset);
                }
            }
            b']' | b'}' if !string => depth = depth.saturating_sub(1),
            _ => (),
        }
    }
    None
}

pub(super) fn jobs(bytes: &[u8]) -> Result<Object, Output> {
    let text =
        str::from_utf8(bytes).map_err(|e| Output::crash(format!("UnicodeDecodeError: {e}")))?;
    let parsed = json::try_parse(text)
        .map_err(|e| Output::diagnostic(1, format!("verify-receipts: {e}\n")))?;
    let end = parsed
        .as_ref()
        .map_or_else(json::Error::offset, |_| text.len());
    if let Some(offset) = nesting_limit(&bytes[..end]) {
        return Err(Output::diagnostic(
            1,
            format!("verify-receipts: nesting reaches {PYTHON_3_9_25_NESTING} at byte {offset}\n"),
        ));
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
