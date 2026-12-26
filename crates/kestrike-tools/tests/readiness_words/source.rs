//! The source reader returns the code of a Rust file. It takes the file's tokens from the lexer
//! crate of the compiler and blanks each comment, a leading byte order mark and a shebang line.
//! It refuses a file that opens with a frontmatter block, which the compiler reads as metadata.

use std::ops::Range;

use kestrike_tools::text::{LONE_RETURN, lone_return};
use ra_ap_rustc_lexer::{self as lexer, FrontmatterAllowed, LiteralKind, TokenKind};

use super::cuts::Reading;

pub(super) const LIFETIME: &str = "a lifetime whose name is no identifier, which the compiler refuses; a character \
     literal of an emoji that never closes reads as one";

pub(super) const RESERVED: &str =
    "a string behind `#`, a guarded string, which edition 2024 reserves";

pub(super) const PREFIXED: &str =
    "a lifetime directly ahead of `#`, a prefix that edition 2024 reserves";

pub(super) const FRONTMATTER: &str = "a frontmatter block; a Rust file that the word tables read opens with code, \
     since the compiler reads the block as metadata";

/// `code` reads each `\r\n` of `text` as `\n` and returns the text with one blank in place of
/// each character of each comment, of a leading byte order mark and of a shebang line. The
/// mask preserves line feeds. A literal token includes its suffix. The mask veils each
/// string and character literal starting immediately after its opening delimiter, or after the
/// `r` of a raw string, through its closing quote and hashes.
///
/// # Errors
///
/// `code` reports the 1-based line of a lone carriage return, of the `---` that opens a
/// frontmatter block, or of the opening of an unterminated block comment, string literal or
/// character literal. A
/// line comment extends across a lone carriage return to the next line feed, and the line cuts
/// end a line at a line feed alone.
pub(super) fn code(text: &str) -> Result<Reading, String> {
    if let Some(line) = lone_return(text) {
        return Err(format!("line {line} holds {LONE_RETURN}"));
    }
    let text = text.replace("\r\n", "\n");
    let mark = if text.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let start = mark + lexer::strip_shebang(&text[mark..]).unwrap_or(0);
    let mut code = String::with_capacity(text.len());
    blank(&mut code, &text[..start]);
    let mut veils: Vec<Range<usize>> = Vec::new();
    let mut at = start;
    let mut leading = true;
    while let Some(token) = lexer::tokenize(&text[at..], fronted(leading)).next() {
        let span = &text[at..at + token.len as usize];
        leading &= token.kind == TokenKind::Whitespace;
        let unclosed = |what: &str| {
            format!(
                "line {} opens {what} that never closes",
                text[..at].matches('\n').count() + 1
            )
        };
        match token.kind {
            TokenKind::Frontmatter { .. } => {
                let dashes = at + span.find("---").unwrap_or_default();
                return Err(format!(
                    "line {} opens {FRONTMATTER}",
                    text[..dashes].matches('\n').count() + 1
                ));
            }
            TokenKind::LineComment { .. }
            | TokenKind::BlockComment {
                terminated: true, ..
            } => blank(&mut code, span),
            TokenKind::BlockComment {
                terminated: false, ..
            } => return Err(unclosed("a block comment")),
            TokenKind::UnknownPrefixLifetime => {
                return Err(format!(
                    "line {} opens {PREFIXED}",
                    text[..at].matches('\n').count() + 1
                ));
            }
            TokenKind::Lifetime {
                starts_with_number: true,
            } if !lexer::is_ident(&span[1..]) => {
                return Err(format!(
                    "line {} opens {LIFETIME}",
                    text[..at].matches('\n').count() + 1
                ));
            }
            TokenKind::GuardedStrPrefix if text[at..].trim_start_matches('#').starts_with('"') => {
                return Err(format!(
                    "line {} opens {RESERVED}",
                    text[..at].matches('\n').count() + 1
                ));
            }
            TokenKind::GuardedStrPrefix => {
                code.push('#');
                at += 1;
                continue;
            }
            TokenKind::Literal { kind, suffix_start } => {
                match closed(kind) {
                    Some(true) => {
                        // A quoted literal opens with `b` or `c`, then `r` or its quote.
                        let open = span.find(['"', '\'', 'r']).unwrap_or_default();
                        veils.push(code.len() + open + 1..code.len() + suffix_start as usize);
                    }
                    Some(false) => return Err(unclosed("a literal")),
                    None => {}
                }
                code.push_str(span);
            }
            _ => code.push_str(span),
        }
        at += span.len();
    }
    Ok(Reading::veiled(code, &veils))
}

/// The lexer reads a frontmatter block while `leading` holds: ahead of the first token other
/// than white space.
fn fronted(leading: bool) -> FrontmatterAllowed {
    if leading {
        FrontmatterAllowed::Yes
    } else {
        FrontmatterAllowed::No
    }
}

fn blank(code: &mut String, span: &str) {
    code.extend(
        span.chars()
            .map(|each| if each == '\n' { '\n' } else { ' ' }),
    );
}

/// `closed` is `None` for a number, and for a string or character literal whether it closes.
fn closed(kind: LiteralKind) -> Option<bool> {
    match kind {
        LiteralKind::Int { .. } | LiteralKind::Float { .. } => None,
        LiteralKind::Char { terminated }
        | LiteralKind::Byte { terminated }
        | LiteralKind::Str { terminated }
        | LiteralKind::ByteStr { terminated }
        | LiteralKind::CStr { terminated } => Some(terminated),
        LiteralKind::RawStr { n_hashes }
        | LiteralKind::RawByteStr { n_hashes }
        | LiteralKind::RawCStr { n_hashes } => Some(n_hashes.is_some()),
    }
}
