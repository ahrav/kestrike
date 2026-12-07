//! Bracket depth can be negative. A comma separates operands only at depth zero.

use super::End;
use crate::text::Text;

/// An empty field before a separator is positional. Whitespace after the final separator contributes no field.
pub fn split_operands(text: &Text) -> Vec<Text> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0isize;
    for (at, &byte) in text.as_bytes().iter().enumerate() {
        match byte {
            b'[' => depth += 1,
            b']' => depth -= 1,
            b',' if depth == 0 => {
                let mut part = Text::new();
                part.push_range(text, start..at);
                parts.push(part.strip());
                start = at + 1;
            }
            _ => (),
        }
    }
    let mut last = Text::new();
    last.push_range(text, start..text.as_bytes().len());
    let last = last.strip();
    if !last.is_empty() {
        parts.push(last);
    }
    parts
}

/// Brackets after a register can select a lane on `aarch64`. Other architecture names use the `x86-64` memory syntax.
pub fn memory(arch: &str, operand: &Text) -> bool {
    if arch == "aarch64" {
        operand.as_bytes().starts_with(b"[")
    } else {
        operand.as_bytes().contains(&b'[')
    }
}

/// An argument offset is relative to that input's first byte. A stack offset is relative to the entry stack pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
    Argument {
        input: usize,
        offset: i128,
    },
    Stack(i128),
    /// Read-only data at an address independent of either input.
    Const,
    /// The address itself depends on the input bytes.
    Selected,
}

/// Only argument and stack locations carry byte offsets. An offset sum outside `i128` refuses the site.
pub fn locate(pointer: Option<Location>, disp: i128) -> Result<Option<Location>, End> {
    let moved = |n: i128| n.checked_add(disp).ok_or_else(End::range);
    Ok(match pointer {
        Some(Location::Argument { input, offset }) => Some(Location::Argument {
            input,
            offset: moved(offset)?,
        }),
        Some(Location::Stack(offset)) => Some(Location::Stack(moved(offset)?)),
        other => other,
    })
}
