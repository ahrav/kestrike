//! The Markdown reader accepts a document whose every line passes its visibility and delimiter
//! checks.
//!
//! The reader follows a fenced block that opens behind at most three spaces and a code span that
//! opens and closes on one line. It reads a line as code exactly where a rendered page shows the
//! line as code, and outside code it refuses each form whose text a page keeps off the page. Each
//! constant below is the text of one refusal.

use std::ops::Range;

/// The bytes between a line's start and its container's content: indentation, a quote mark, a
/// bullet and an ordered item's number.
const CONTAINER: &[u8] = b" \t>*+-0123456789.)";

/// The first word of the info string of a fenced block that a page draws.
const DIAGRAMS: [&str; 5] = ["mermaid", "geojson", "topojson", "stl", "math"];

/// These markers identify bare addresses whose link text can absorb an adjacent backtick.
const ADDRESSES: [&str; 4] = ["://", "www.", "mailto:", "xmpp:"];

pub(super) const BEHIND: &str = "a fence run behind a list or quote mark, a tab or more than three spaces; a \
     Markdown document that the word tables read opens a fenced block behind at most \
     three spaces, so the reader follows the block as a page does";

pub(super) const DIAGRAM: &str = "the fence of a block that a page draws as a diagram; a Markdown document that \
     the word tables read writes each fenced block as text, since the page shows the \
     drawing in place of a diagram block's text";

pub(super) const INDENT: &str = "a fence run inside a fenced block at another indent than the block's fence; \
     a Markdown document that the word tables read closes a fenced block at its \
     fence's indent, so the reader ends the block where a page does";

pub(super) const LEFT: &str = "a line of a fenced block left of the block's fence; a Markdown document that the \
     word tables read keeps each line of an indented fenced block at its fence's \
     indent or deeper, since a page ends the block of a list item at such a line";

pub(super) const ADDRESS: &str = "a run of backticks behind a bare address; a Markdown document that the \
     word tables read sets white space between an address and a code span, \
     since a page links an address through a backtick that follows it";

pub(super) const UNPAIRED: &str = "a run of backticks that no run of its length follows on the line; a \
     Markdown document that the word tables read opens and closes each \
     code span on one line, so the reader pairs the runs as a page does";

pub(super) const DEFINITION: &str = "a `[` that opens the line with no `]` on the line behind it, or with `]:`; a \
     Markdown document that the word tables read holds no link reference \
     definition, whose label, destination and title a page does not show";

pub(super) const HTML: &str = "`<` directly ahead of a character, outside a code span and a fenced \
     block; a Markdown document that the word tables read holds no HTML \
     element and no address in angle brackets, since a page shows neither \
     an element's attributes nor the text of a hidden element, so the \
     writer sets the text in a code span";

pub(super) const IMAGE: &str = "`![` outside a code span and a fenced block; a Markdown document that \
     the word tables read holds no image, whose alternative text and title \
     a page does not show";

pub(super) const TITLE: &str = "a link whose parentheses hold white space, a control character or the \
     line's end ahead of the closing `)`; a Markdown document that the word \
     tables read writes a link as `[text](destination)` on one line, since \
     a page does not show a link's title";

pub(super) const SEPARATOR: &str = "a code span over a cell separator of a table's row; a Markdown document that the \
     word tables read writes a `|` of a code span in a table as `\\|`, since a page \
     splits the row into cells ahead of its code spans";

pub(super) const CELLS: &str = "more cells than the delimiter row of its table; a Markdown document that the \
     word tables read gives a table's row at most the cells of that row, since a \
     page drops the cells behind them";

struct Fence {
    mark: u8,
    length: usize,
    indent: usize,
}

/// `shown` returns `Ok` when `text` passes the reader's visibility and delimiter checks, with the
/// byte range of each link's destination outside a code span and a fenced block, in rising order.
/// `text` ends its lines with line feeds.
///
/// # Errors
///
/// The error is `line {n} holds {form}`, where `n` counts the first refused line from 1 and `form`
/// is the refusal's constant. `shown` reports the first line containing `<!--` before checking
/// other forms.
pub(super) fn shown(text: &str) -> Result<Vec<Range<usize>>, String> {
    if let Some(at) = text.find("<!--") {
        return Err(format!(
            "line {} holds `<!--`; a Markdown document that the word tables read holds no HTML \
             comment and no comment opener, inside a fenced block or outside one, so the writer \
             takes it out of the document",
            text[..at].matches('\n').count() + 1
        ));
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut fence: Option<Fence> = None;
    let mut width: Option<usize> = None;
    let mut destinations = Vec::new();
    let mut start = 0;
    for (index, line) in lines.iter().enumerate() {
        let refused = |form: &str| format!("line {} holds {form}", index + 1);
        let offset = start;
        start += line.len() + 1;
        if let Some(open) = &fence {
            if closes(line, open).map_err(refused)? {
                fence = None;
            }
            continue;
        }
        if let Some(open) = opens(line).map_err(refused)? {
            fence = Some(open);
            width = None;
            continue;
        }
        let spans = spans(line).map_err(refused)?;
        let linked = prose(line, &spans).map_err(refused)?;
        destinations.extend(
            linked
                .into_iter()
                .map(|found| offset + found.start..offset + found.end),
        );
        if line.trim_matches([' ', '\t']).is_empty() {
            width = None;
        } else if let Some(cells) = delimiter(line) {
            width = Some(cells);
        }
        let header = lines.get(index + 1).and_then(|next| delimiter(next));
        if let Some(cells) = width.or(header) {
            row(line, &spans, cells).map_err(refused)?;
        }
    }
    Ok(destinations)
}

fn run(bytes: &[u8], mark: u8) -> usize {
    bytes.iter().take_while(|&&byte| byte == mark).count()
}

/// `opens` returns the fence that `line`, a line outside a fenced block, opens, and `None` for a
/// line of prose.
fn opens(line: &str) -> Result<Option<Fence>, &'static str> {
    let bytes = line.as_bytes();
    let indent = run(bytes, b' ');
    let behind = bytes
        .iter()
        .take_while(|byte| CONTAINER.contains(byte))
        .count();
    let (at, mark) = match bytes.get(indent) {
        Some(&mark @ (b'`' | b'~')) => (indent, mark),
        _ => match bytes.get(behind) {
            Some(&mark @ (b'`' | b'~')) => (behind, mark),
            _ => return Ok(None),
        },
    };
    let length = run(&bytes[at..], mark);
    let info = &line[at + length..];
    if length < 3 || (mark == b'`' && info.contains('`')) {
        return Ok(None);
    }
    if at != indent || indent > 3 {
        return Err(BEHIND);
    }
    let named = info.trim_matches([' ', '\t']).split([' ', '\t']).next();
    if named.is_some_and(|word| DIAGRAMS.iter().any(|name| word.eq_ignore_ascii_case(name))) {
        return Err(DIAGRAM);
    }
    Ok(Some(Fence {
        mark,
        length,
        indent,
    }))
}

/// `closes` returns `true` where `line` closes the fenced block `open` at the fence's indent.
fn closes(line: &str, open: &Fence) -> Result<bool, &'static str> {
    let bytes = line.as_bytes();
    let indent = run(bytes, b' ');
    let rest = line.trim_start_matches([' ', '\t']);
    let length = run(rest.as_bytes(), open.mark);
    let closing = length >= open.length && rest[length..].trim_matches([' ', '\t']).is_empty();
    if closing {
        return if line.len() - rest.len() == indent && indent == open.indent {
            Ok(true)
        } else {
            Err(INDENT)
        };
    }
    if indent < open.indent && !rest.is_empty() {
        return Err(LEFT);
    }
    Ok(false)
}

fn escaped(bytes: &[u8], at: usize) -> bool {
    let slashes = bytes[..at].iter().rev().take_while(|&&byte| byte == b'\\');
    slashes.count() % 2 == 1
}

/// `spans` returns the byte range of each code span of `line`, its two runs included. A backslash
/// outside a span escapes the byte behind it.
fn spans(line: &str) -> Result<Vec<Range<usize>>, &'static str> {
    let bytes = line.as_bytes();
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'`' => {
                let length = run(&bytes[at..], b'`');
                let from = found.last().map_or(0, |span| span.end);
                let word = line[from..at]
                    .rsplit([' ', '\t'])
                    .next()
                    .unwrap_or_default();
                let word = word.to_ascii_lowercase();
                if ADDRESSES.iter().any(|mark| word.contains(mark)) {
                    return Err(ADDRESS);
                }
                let Some(close) = closer(bytes, at + length, length) else {
                    return Err(UNPAIRED);
                };
                found.push(at..close + length);
                at = close + length;
            }
            _ => at += 1,
        }
    }
    Ok(found)
}

fn closer(bytes: &[u8], mut at: usize, length: usize) -> Option<usize> {
    while at < bytes.len() {
        if bytes[at] == b'`' {
            let found = run(&bytes[at..], b'`');
            if found == length {
                return Some(at);
            }
            at += found;
        } else {
            at += 1;
        }
    }
    None
}

/// `prose` passes a line outside a fenced block and returns the byte range of each link's
/// destination on it, the text between `](` and the closing `)`.
fn prose(line: &str, spans: &[Range<usize>]) -> Result<Vec<Range<usize>>, &'static str> {
    let bytes = line.as_bytes();
    let lead = bytes
        .iter()
        .take_while(|byte| CONTAINER.contains(byte))
        .count();
    if bytes.get(lead) == Some(&b'[') {
        let close = (lead + 1..bytes.len()).find(|&at| bytes[at] == b']' && !escaped(bytes, at));
        if close.is_none_or(|close| bytes.get(close + 1) == Some(&b':')) {
            return Err(DEFINITION);
        }
    }
    let mut destinations = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if let Some(span) = spans.iter().find(|span| span.contains(&at)) {
            at = span.end;
            continue;
        }
        match (bytes[at], bytes.get(at + 1)) {
            (b'<', Some(next)) if !matches!(next, b' ' | b'\t') => {
                return Err(HTML);
            }
            (b'!', Some(b'[')) => {
                return Err(IMAGE);
            }
            (b']', Some(b'(')) => {
                let close = destination(bytes, at + 2)?;
                destinations.push(at + 2..close);
                at = close;
            }
            _ => {}
        }
        at += 1;
    }
    Ok(destinations)
}

/// `destination` returns the place of the `)` that closes a link's parentheses, opened ahead of
/// `at`, where they hold one destination up to it on the line.
fn destination(bytes: &[u8], mut at: usize) -> Result<usize, &'static str> {
    let mut depth = 0_usize;
    loop {
        match bytes.get(at) {
            Some(b'\\') => at += 1,
            Some(b'(') => depth += 1,
            Some(b')') if depth == 0 => return Ok(at),
            Some(b')') => depth -= 1,
            Some(byte) if *byte > b' ' && *byte != 0x7f => {}
            _ => {
                return Err(TITLE);
            }
        }
        at += 1;
    }
}

fn row_of(line: &str) -> &str {
    line.trim_start_matches([' ', '\t', '\x0b', '\x0c', '>'])
        .trim_end_matches([' ', '\t', '\x0b', '\x0c'])
}

/// `delimiter` returns the cell count of a line that can stand as a table's delimiter row: hyphens
/// with a `|` or a `:`, among `|`, `:` and white space.
fn delimiter(line: &str) -> Option<usize> {
    let row = row_of(line);
    let marks = |byte: u8| matches!(byte, b'|' | b'-' | b':' | b' ' | b'\t' | 0x0b | 0x0c);
    (row.contains('-') && (row.contains('|') || row.contains(':')) && row.bytes().all(marks))
        .then(|| cells(row))
}

/// `cells` counts the cells of `row` as a page splits it: at each `|` behind an even count of
/// backslashes, with one `|` at the row's start and one at its end closing no cell.
fn cells(row: &str) -> usize {
    let bytes = row.as_bytes();
    let cuts: Vec<usize> = (0..bytes.len())
        .filter(|&at| bytes[at] == b'|' && !escaped(bytes, at))
        .collect();
    let leading = usize::from(cuts.first() == Some(&0));
    let trailing = usize::from(bytes.len() > 1 && cuts.last() == Some(&(bytes.len() - 1)));
    cuts.len() + 1 - leading - trailing
}

fn row(line: &str, spans: &[Range<usize>], width: usize) -> Result<(), &'static str> {
    let bytes = line.as_bytes();
    let separates = |at: usize| bytes[at] == b'|' && !escaped(bytes, at);
    if spans.iter().any(|span| span.clone().any(separates)) {
        return Err(SEPARATOR);
    }
    if cells(row_of(line)) > width {
        return Err(CELLS);
    }
    Ok(())
}
