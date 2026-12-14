//! The views of a Rust source in which patterns find code alone. Each view holds one byte for
//! each byte of the source and keeps every line feed, so a byte offset and a line number of a view
//! are the source's.

use std::collections::BTreeMap;

use super::shared::Crash;
use crate::rust_text::{Lexeme, blank, lexemes};
use crate::text::{Text, text};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Views {
    code: String,
    masked: String,
    strings: BTreeMap<usize, String>,
}

impl Views {
    /// The source with each comment blanked: one space for each byte, each line feed kept.
    pub fn code(&self) -> &str {
        &self.code
    }

    /// The code with each string and char literal blanked behind its first byte, which is a
    /// quote or the `r` of a raw string.
    pub fn masked(&self) -> &str {
        &self.masked
    }

    /// The value of the string literal whose first byte stands at `offset`: the text between the
    /// quotes, each escape as written.
    pub fn string(&self, offset: usize) -> Option<&str> {
        self.strings.get(&offset).map(String::as_str)
    }

    /// Each string literal's first offset with its value, in source order.
    pub fn strings(&self) -> impl Iterator<Item = (usize, &str)> {
        self.strings
            .iter()
            .map(|(&offset, value)| (offset, value.as_str()))
    }
}

/// Block comments nest. With `cut`, a block comment that never closes is a comment to the end of
/// `source`.
///
/// # Errors
///
/// Without `cut`, a block comment that never closes is the crash
/// `<label>:<line> opens a block comment that never closes`, the line counted from 1.
pub fn rust_views(source: &str, label: &Text, cut: bool) -> Result<Views, Crash> {
    let mut code = String::with_capacity(source.len());
    let mut masked = String::with_capacity(source.len());
    let mut strings = BTreeMap::new();
    let mut start = 0;
    for (kind, begin, end) in lexemes(source) {
        let lexeme = &source[begin..end];
        code.push_str(&source[start..begin]);
        masked.push_str(&source[start..begin]);
        match kind {
            Lexeme::Unclosed if !cut => {
                let line = source[..begin].matches('\n').count() + 1;
                return Err(Crash::new(text!(
                    label,
                    ":",
                    line,
                    " opens a block comment that never closes"
                )));
            }
            Lexeme::Comment | Lexeme::Unclosed => {
                let blanked = blank(lexeme);
                code.push_str(&blanked);
                masked.push_str(&blanked);
            }
            Lexeme::String | Lexeme::Char => {
                code.push_str(lexeme);
                // A literal opens with one ASCII byte, so offset 1 is a character boundary.
                masked.push_str(&lexeme[..1]);
                masked.push_str(&blank(&lexeme[1..]));
                if kind == Lexeme::String {
                    strings.insert(begin, string_value(lexeme).to_owned());
                }
            }
        }
        start = end;
    }
    code.push_str(&source[start..]);
    masked.push_str(&source[start..]);
    Ok(Views {
        code,
        masked,
        strings,
    })
}

/// `lexeme` is a string literal that holds both of its quotes, as the lexer yields one, so each
/// slice below stays inside it.
fn string_value(lexeme: &str) -> &str {
    let Some(rest) = lexeme.strip_prefix('r') else {
        return &lexeme[1..lexeme.len() - 1];
    };
    let marks = rest.bytes().take_while(|&byte| byte == b'#').count();
    &rest[marks + 1..rest.len() - marks - 1]
}
