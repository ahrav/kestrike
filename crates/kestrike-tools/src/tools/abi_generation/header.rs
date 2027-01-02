//! The C header as a compiler takes its text, for the comparison of `abi-generation`.
//!
//! [`read`] gives a header's normal form and its generation. The normal form follows the order in
//! which a compiler reads a source: a backslash with a line feed behind it joins two lines, a
//! comment reads as one blank, and a run of blanks reads as one. A directive ends at its line's
//! end, and every other line end is a blank. Two headers of one normal form give a compiler one
//! sequence of tokens. The reverse does not hold: a blank that joins or leaves between two tokens
//! is a difference here, though a compiler reads both alike.
//!
//! The reader holds a header to the forms in which that order is the whole of what a compiler
//! does ahead of its tokens, and refuses each other form by name: a carriage return, a trigraph,
//! a backslash with blanks behind it at a line's end, a quote directly behind a name or a number,
//! a directive opened with `%:`, and a file named otherwise than by `#include` with one plain
//! name. In each of them a compiler can read code where this reader reads a comment or a blank.
//!
//! The generation has one definition: a `#define` of the name as an object, with one number from
//! 1 to `u32::MAX` in plain decimal digits, outside every condition but the header's guard, and
//! no `#undef`. Its line stays in the normal form at its place, without its digits, so a
//! definition that moves is a difference.

/// The name the header defines as the generation of the interface's ABI.
pub(super) const GENERATION: &str = "KESTRIKE_ABI_VERSION";

/// What the check holds of one header.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Header {
    /// The lines of the normal form: each directive, and each run of the lines between two
    /// directives as one line. The line that defines the generation stands at its place without
    /// its digits.
    pub(super) pins: Vec<Vec<u8>>,
    /// The number the header defines [`GENERATION`] as.
    pub(super) generation: u32,
}

/// The bytes a compiler reads as blank space inside a line.
fn blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | 0x0b | 0x0c)
}

/// The bytes of a name or a number: a letter, a digit, an underscore, a dollar sign, and each
/// byte of a character outside ASCII.
fn worded(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || !byte.is_ascii()
}

/// `plain` refuses a text that holds a carriage return, a trigraph, or a backslash with blanks
/// and then a line feed behind it. A compiler can take each as a line end, as another character
/// or as a splice, and this reader takes it as none of them.
fn plain(text: &[u8]) -> Result<(), String> {
    let line = |at: usize| 1 + text[..at].iter().filter(|&&byte| byte == b'\n').count();
    if let Some(at) = text.iter().position(|&byte| byte == b'\r') {
        return Err(format!(
            "line {} holds a carriage return, and its line ends are line feeds alone",
            line(at)
        ));
    }
    let trigraph = |three: &[u8]| three.starts_with(b"??") && b"=/'()!<>-".contains(&three[2]);
    if let Some(at) = text.windows(3).position(trigraph) {
        return Err(format!("line {} holds a trigraph", line(at)));
    }
    let spaced = |&at: &usize| {
        let behind = &text[at + 1..];
        let blanks = behind.iter().take_while(|&&byte| blank(byte)).count();
        text[at] == b'\\' && blanks > 0 && behind.get(blanks) == Some(&b'\n')
    };
    match (0..text.len()).find(spaced) {
        Some(at) => Err(format!(
            "line {} ends in a backslash with blanks behind it",
            line(at)
        )),
        None => Ok(()),
    }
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

/// One line of the text behind its splices: the number in the stored text of the line that holds
/// its first byte, and its bytes.
type Line = (usize, Vec<u8>);

/// `lines` returns the lines of `text` behind its splices, each without its comments and with one
/// blank for each run of blanks between two of its other bytes. A literal keeps its bytes, so a
/// comment mark inside one opens no comment. A `//` outside a literal and a comment hides the rest
/// of its line.
///
/// # Errors
///
/// `lines` names the line that opens a comment that no `*/` closes, the line that opens a literal
/// that no quote closes on the same line, and the line of a quote that stands directly behind a
/// name or a number: a prefixed or raw literal, or a digit separator, whose end a compiler finds
/// by another rule than [`closing`].
fn lines(text: &[u8]) -> Result<Vec<Line>, String> {
    let (code, origin) = spliced(text);
    let mut lines: Vec<Line> = vec![(1, Vec::new())];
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
            lines.push((0, Vec::new()));
            (at, gap) = (at + 1, false);
        } else if blank(rest[0]) {
            (at, gap) = (at + 1, true);
        } else {
            let (first, line) = lines.last_mut().expect("the list holds a line");
            if line.is_empty() {
                *first = origin[at];
            } else if gap {
                line.push(b' ');
            }
            let quoted = matches!(rest[0], b'"' | b'\'');
            if quoted && at > 0 && worded(code[at - 1]) {
                let line = origin[at];
                return Err(format!(
                    "line {line} holds a quote directly behind a name or a number"
                ));
            }
            let end = match quoted {
                true => closing(rest).ok_or_else(|| {
                    let line = origin[at];
                    format!("the literal that line {line} opens is not closed on its line")
                })?,
                false => 0,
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
fn normal(lines: Vec<Line>) -> Vec<Line> {
    let mut normal: Vec<Line> = Vec::new();
    let mut run = false;
    for (first, line) in lines.into_iter().filter(|(_, line)| !line.is_empty()) {
        let directive = line.starts_with(b"#") || line.starts_with(b"%:");
        match normal.last_mut() {
            Some((_, last)) if run && !directive => {
                last.push(b' ');
                last.extend_from_slice(&line);
            }
            _ => normal.push((first, line)),
        }
        run = !directive;
    }
    normal
}

/// The name of the directive that the normal line `line` holds and what stands behind the name,
/// and `None` for a line that `#` does not open.
fn directive(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let rest = line.strip_prefix(b"#")?;
    let rest = rest.strip_prefix(b" ").unwrap_or(rest);
    let end = rest.iter().position(|&byte| !worded(byte));
    let (name, behind) = rest.split_at(end.unwrap_or(rest.len()));
    Some((name, behind.strip_prefix(b" ").unwrap_or(behind)))
}

/// What stands behind the generation's name where `operand`, a directive's, opens with that name
/// as a whole word.
fn behind(operand: &[u8]) -> Option<&[u8]> {
    let end = operand.iter().position(|&byte| !worded(byte));
    let (name, rest) = operand.split_at(end.unwrap_or(operand.len()));
    (name == GENERATION.as_bytes()).then_some(rest)
}

/// Whether `operand`, an `#include`'s, names one file between angle brackets or quotes by
/// letters, digits and the marks of a path alone. A comment mark inside angle brackets is a
/// comment to this reader and a part of the name to a compiler, and it leaves no such operand.
fn named(operand: &[u8]) -> bool {
    let name = match operand {
        [b'<', name @ .., b'>'] | [b'"', name @ .., b'"'] => name,
        _ => return false,
    };
    let marks = |byte: &u8| byte.is_ascii_alphanumeric() || b"._-+/".contains(byte);
    !name.is_empty() && name.iter().all(marks)
}

/// The number `word` writes in decimal digits alone, with no leading zero, from 1 to `u32::MAX`,
/// the greatest the record's second head word holds: a compiler reads a number that `0` opens in
/// another base, and zero is the number no generation holds.
fn generation(word: &[u8]) -> Result<u32, String> {
    let digits = !word.is_empty() && word.iter().all(u8::is_ascii_digit);
    if !digits || (word != b"0" && word.starts_with(b"0")) {
        return Err(format!(
            "its line defines {GENERATION} as no decimal number"
        ));
    }
    let written = String::from_utf8_lossy(word);
    let read = written.parse::<u32>().ok().filter(|&number| number > 0);
    read.ok_or_else(|| {
        format!(
            "its line defines {GENERATION} as {written}, which is no number from 1 to {}",
            u32::MAX
        )
    })
}

/// `read` returns the normal form of the header `text`, in which the one line that defines
/// [`GENERATION`] stands without its digits, and the number of that line.
///
/// # Errors
///
/// `read` returns one sentence for a header it cannot read: the refusals of [`plain`] and of
/// [`lines`]; a directive opened with `%:`; a file named otherwise than by `#include` with one
/// plain name; a condition that no line closes and a line that belongs to a condition no line
/// opens; an `#undef` of [`GENERATION`]; and a header in which no line, or more than one, defines
/// [`GENERATION`], or in which the one line defines it as a function-like macro, under a
/// condition that is not the header's guard, or as another value than one number of
/// [`generation`]. The header's guard is the condition of its first directive, an `#ifndef` of
/// one name that the next directive defines with no value, while no `#else` and no `#elif`
/// continues it.
pub(super) fn read(text: &[u8]) -> Result<Header, String> {
    plain(text)?;
    let mut pins = normal(lines(text)?);
    // Each open condition with the line that opens it, and whether it is the header's guard.
    let mut open: Vec<(usize, bool)> = Vec::new();
    // Each definition of the generation: its place among the pins, whether it stands outside
    // every condition but the guard, and what stands behind the name.
    let mut defined: Vec<(usize, bool, Vec<u8>)> = Vec::new();
    let mut first = true;
    for (at, (line, pin)) in pins.iter().enumerate() {
        let file = || {
            format!("line {line} names a file in another form than #include with one plain name")
        };
        if pin.starts_with(b"%:") {
            return Err(format!("line {line} opens a directive with %:"));
        }
        let asks = |word: &[u8]| pin.windows(word.len()).any(|held| held == word);
        if asks(b"__has_include") || asks(b"__has_embed") {
            return Err(file());
        }
        let Some((name, operand)) = directive(pin) else {
            continue;
        };
        let apart = || format!("line {line} belongs to a condition that no line opens");
        match name {
            b"if" | b"ifdef" | b"ifndef" => {
                let next = pins[at + 1..].iter().find_map(|(_, pin)| directive(pin));
                let one = !operand.is_empty() && operand.iter().all(|&byte| worded(byte));
                let guard = first && name == b"ifndef" && one;
                open.push((*line, guard && next == Some((&b"define"[..], operand))));
            }
            b"elif" | b"elifdef" | b"elifndef" | b"else" => {
                open.last_mut().ok_or_else(apart)?.1 = false;
            }
            b"endif" => drop(open.pop().ok_or_else(apart)?),
            b"include" if named(operand) => {}
            b"include" | b"include_next" | b"import" | b"embed" => return Err(file()),
            b"define" | b"undef" => {
                if let Some(rest) = behind(operand) {
                    if name == b"undef" {
                        return Err(format!("line {line} undefines {GENERATION}"));
                    }
                    let free = open.iter().all(|&(_, guard)| guard);
                    defined.push((at, free, rest.to_vec()));
                }
            }
            _ => {}
        }
        first = false;
    }
    if let Some((line, _)) = open.first() {
        return Err(format!(
            "the condition that line {line} opens is not closed"
        ));
    }
    let (at, free, value) = match &defined[..] {
        [] => return Err(format!("no line defines {GENERATION}")),
        [one] => one,
        _ => return Err(format!("{} lines define {GENERATION}", defined.len())),
    };
    if value.starts_with(b"(") {
        return Err(format!(
            "its line defines {GENERATION} as a function-like macro"
        ));
    }
    if !free {
        return Err(format!(
            "its line defines {GENERATION} under a condition that is not the header's guard"
        ));
    }
    let generation = generation(value.strip_prefix(b" ").unwrap_or(value))?;
    pins[*at].1 = format!("#define {GENERATION}").into_bytes();
    let pins = pins.into_iter().map(|(_, pin)| pin).collect();
    Ok(Header { pins, generation })
}

#[cfg(test)]
#[path = "header_tests.rs"]
mod tests;
