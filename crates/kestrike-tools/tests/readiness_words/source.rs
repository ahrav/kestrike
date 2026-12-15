//! The source reader gives the code of a Rust file: the text with each comment blanked.

use std::ops::Range;
use std::path::Path;

use kestrike_tools::rust_text::{self, Lexeme};

use super::cuts::Reading;

/// `code` returns `text` with one blank in place of each character of each comment and each line
/// feed kept, as [`rust_text::code_text`] gives it. Its mask veils each string and character
/// literal behind the literal's first character, the ranges [`rust_text::masked_literals`] blanks.
///
/// # Errors
///
/// `code` returns the line, counted from 1, that opens a block comment that never closes.
pub(super) fn code(text: &str) -> Result<Reading, String> {
    let code = rust_text::code_text(text, Path::new("")).map_err(|open| {
        format!(
            "line {} opens a block comment that never closes",
            open.line()
        )
    })?;
    let veils: Vec<Range<usize>> = rust_text::lexemes(&code)
        .into_iter()
        .filter(|(kind, ..)| matches!(kind, Lexeme::String | Lexeme::Char))
        .map(|(_, start, end)| start + 1..end)
        .collect();
    Ok(Reading::veiled(code, &veils))
}
