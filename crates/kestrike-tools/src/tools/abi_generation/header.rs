//! The C header as a compiler takes its text, for the comparison of `abi-generation`.
//!
//! [`read`] gives a header's normal form and its generation. The normal form follows the order in
//! which a compiler reads a source: a backslash with a line feed behind it joins two lines, a
//! comment reads as one blank, and a run of blanks reads as one. A directive ends at its line's
//! end, and every other line end is a blank. Two headers of one normal form give a compiler one
//! sequence of tokens. The reverse does not hold: a blank that joins or leaves between two tokens
//! is a difference here, though a compiler reads both alike.

/// The name the header defines as the generation of the interface's ABI.
pub(super) const GENERATION: &str = "KESTRIKE_ABI_VERSION";

/// What the check holds of one header.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Header {
    /// The lines of the normal form without the generation's definition: each directive, and each
    /// run of the lines between two directives as one line.
    pub(super) pins: Vec<Vec<u8>>,
    /// The number the header defines [`GENERATION`] as.
    pub(super) generation: u64,
}

/// The bytes a compiler reads as blank space inside a line.
fn blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | 0x0b | 0x0c | b'\r')
}

/// `spliced` returns `text` without each backslash that a line feed follows and without that line
/// feed, and for each byte it keeps the number of the byte's line in `text`.
fn spliced(text: &[u8]) -> (Vec<u8>, Vec<usize>) {
    let (mut code, mut origin) = (Vec::new(), Vec::new());
    let (mut at, mut line) = (0, 1);
    while let Some(&byte) = text.get(at) {
        if byte == b'\\' && text.get(at + 1) == Some(&b'\n') {
            at += 2;
            line += 1;
            continue;
        }
        code.push(byte);
        origin.push(line);
        line += usize::from(byte == b'\n');
        at += 1;
    }
    (code, origin)
}

/// `closing` returns the index in `rest` of the quote that closes the string or character literal
/// `rest` opens with, a backslash taking the byte behind it along, and `None` where the line or
/// the text ends first.
fn closing(rest: &[u8]) -> Option<usize> {
    let mut at = 1;
    while let Some(&byte) = rest.get(at) {
        match byte {
            b'\n' => return None,
            b'\\' => at += 2,
            byte if byte == rest[0] => return Some(at),
            _ => at += 1,
        }
    }
    None
}

/// `lines` returns the lines of `text` behind its splices, each without its comments and with one
/// blank for each run of blanks between two of its other bytes. A literal keeps its bytes, so a
/// comment mark inside one opens no comment. A `//` outside a literal and a comment hides the rest
/// of its line.
///
/// # Errors
///
/// `lines` names the line that opens a comment that no `*/` closes, and the line that opens a
/// literal that no quote closes on the same line.
fn lines(text: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    let (code, origin) = spliced(text);
    let mut lines = vec![Vec::new()];
    let (mut at, mut gap) = (0, false);
    while at < code.len() {
        let rest = &code[at..];
        if rest.starts_with(b"/*") {
            let body = &rest[2..];
            let end = body.windows(2).position(|pair| pair == b"*/");
            let end = end.ok_or_else(|| {
                format!("the comment that line {} opens is not closed", origin[at])
            })?;
            (at, gap) = (at + end + 4, true);
        } else if rest.starts_with(b"//") {
            let end = rest.iter().position(|&byte| byte == b'\n');
            (at, gap) = (at + end.unwrap_or(rest.len()), true);
        } else if rest[0] == b'\n' {
            lines.push(Vec::new());
            (at, gap) = (at + 1, false);
        } else if blank(rest[0]) {
            (at, gap) = (at + 1, true);
        } else {
            let line = lines.last_mut().expect("the list holds a line");
            if gap && !line.is_empty() {
                line.push(b' ');
            }
            let end = match rest[0] {
                b'"' | b'\'' => closing(rest).ok_or_else(|| {
                    let line = origin[at];
                    format!("the literal that line {line} opens is not closed on its line")
                })?,
                _ => 0,
            };
            line.extend_from_slice(&rest[..=end]);
            (at, gap) = (at + end + 1, false);
        }
    }
    Ok(lines)
}

/// `normal` joins each run of `lines` between two directives into one line, with one blank between
/// two of them, and leaves empty lines out. A directive is a line that `#` opens, or `%:`, a
/// compiler's other spelling of that mark.
fn normal(lines: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    let mut normal: Vec<Vec<u8>> = Vec::new();
    let mut run = false;
    for line in lines.into_iter().filter(|line| !line.is_empty()) {
        let directive = line.starts_with(b"#") || line.starts_with(b"%:");
        match normal.last_mut() {
            Some(last) if run && !directive => {
                last.push(b' ');
                last.extend_from_slice(&line);
            }
            _ => normal.push(line),
        }
        run = !directive;
    }
    normal
}

/// The number `word` writes in decimal digits alone, with no leading zero: a compiler reads a
/// number that `0` opens in another base.
fn decimal(word: &[u8]) -> Option<u64> {
    let plain = word.iter().all(u8::is_ascii_digit) && (word == b"0" || !word.starts_with(b"0"));
    let word = std::str::from_utf8(word).ok().filter(|_| plain)?;
    word.parse().ok()
}

/// `read` returns the normal form of the header `text` without the one line that defines
/// [`GENERATION`], and the number of that line.
///
/// # Errors
///
/// `read` returns one sentence for a header it cannot read: the refusals of [`lines`], and a
/// header in which no line, or more than one, defines [`GENERATION`], or in which the one line
/// gives it another value than one decimal number.
pub(super) fn read(text: &[u8]) -> Result<Header, String> {
    let mut pins = normal(lines(text)?);
    let defined = |line: &Vec<u8>| {
        let words = line.strip_prefix(b"#")?.split(|&byte| byte == b' ');
        let words: Vec<&[u8]> = words.filter(|word| !word.is_empty()).collect();
        let named =
            words.first() == Some(&&b"define"[..]) && words.get(1) == Some(&GENERATION.as_bytes());
        named.then(|| match words[2..] {
            [value] => decimal(value),
            _ => None,
        })
    };
    let found: Vec<(usize, Option<u64>)> = pins
        .iter()
        .enumerate()
        .filter_map(|(at, line)| Some((at, defined(line)?)))
        .collect();
    match found[..] {
        [(at, Some(generation))] => {
            pins.remove(at);
            Ok(Header { pins, generation })
        }
        [(_, None)] => Err(format!(
            "its line defines {GENERATION} as no decimal number"
        )),
        [] => Err(format!("no line defines {GENERATION}")),
        _ => Err(format!("{} lines define {GENERATION}", found.len())),
    }
}

#[cfg(test)]
#[path = "header_tests.rs"]
mod tests;
