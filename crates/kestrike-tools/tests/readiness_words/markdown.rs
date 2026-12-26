//! The Markdown reader accepts a document whose every line passes its visibility and delimiter
//! checks.
//!
//! The reader treats fenced blocks indented by at most three spaces and single-line code spans as
//! code. Outside code, the reader rejects forms that hide text when rendered and forms whose
//! spans, fences or links a page pairs differently than the reader does.

use std::ops::Range;

use kestrike_tools::readiness;

/// The bytes between a line's start and its container's content: indentation, a quote mark, a
/// bullet and an ordered item's number.
const CONTAINER: &[u8] = b" \t>*+-0123456789.)";

/// The first word of the info string of a fenced block that a page draws.
const DIAGRAMS: [&str; 5] = ["mermaid", "geojson", "topojson", "stl", "math"];

/// These markers identify bare addresses whose link text can absorb an adjacent backtick.
const ADDRESSES: [&str; 4] = ["://", "www.", "mailto:", "xmpp:"];

/// The reader uses the same length limit for backtick runs and opening fence runs.
const LONGEST: usize = 80;

/// The deepest nesting of parentheses at which a page reads a link's destination.
const DEEPEST: usize = 32;

pub(super) const BOM: &str = "a byte order mark ahead of its first character; a Markdown document that the \
     word tables read opens with the text of its first line, since a page reads \
     that line without the mark";

pub(super) const LONG: &str = "a run of more than 80 backticks, or of more than 80 tildes that opens its line; a \
     Markdown document that the word tables read opens a code span and a fenced block \
     with a run of at most 80, the longest run with which a page opens a code span and \
     the longest fence the reader follows";

pub(super) const INFO: &str = "a fence whose info string holds `&` or `\\`; a Markdown document that the word \
     tables read writes an info string in plain characters, since a page decodes a \
     character reference and an escape before it reads the block's language";

pub(super) const MATH: &str = "`$` outside a code span and a fenced block; a Markdown document that the word \
     tables read sets a dollar sign in a code span or a fenced block, since a page can \
     draw the text between two dollar signs as math in place of the text";

pub(super) const TICK: &str = "a backtick inside a link's parentheses; a Markdown document that the word tables \
     read writes a link's destination with no backtick, since a page reads the \
     destination ahead of the code span that the backtick opens for the reader";

pub(super) const CARRIED: &str = "a `](` whose `[` stands in another cell of its table's row, or ahead of a line at \
     which a page can end the paragraph; a Markdown document that the word tables \
     read opens and closes a link's text in one cell and one paragraph, since a page \
     shows the parentheses of a `](` whose `[` it reads in another";

pub(super) const CODED: &str = "a link on a line that a page can read as a line of an indented code block: the \
     line's text stands behind a tab, or four or more columns behind the text of its \
     innermost list item and its own marks, and the line continues no paragraph; a \
     Markdown document that the word tables read sets such a text in a fenced block, \
     since a page shows a link form of a code block with its parentheses";

pub(super) const DEEP: &str = "a link whose parentheses nest more than 32 pairs of parentheses; a Markdown \
     document that the word tables read nests at most 32 pairs in a link's \
     parentheses, since a page reads no link at a deeper pair and can close the `[` \
     ahead of it as a link";

pub(super) const OPENER: &str = "an unescaped `[` inside a link's parentheses; a Markdown document that the word \
     tables read writes a `[` of a link's destination as `\\[`, since a page that shows \
     the parentheses reads the `[` as the opener of a link behind them";

pub(super) const REOPENED: &str = "a `](` that closes a `[` ahead of a link, where a later `[` stands behind that \
     link; a Markdown document that the word tables read closes such a `[` with no \
     `](`, since a page can read the pair as a link around the first and hide its \
     parentheses";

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

pub(super) const SWALLOWED: &str = "a `[` behind a bare address; a Markdown document that the word tables read sets \
     white space between an address and a `[`, since a page links an address through \
     a `[` that follows it and shows the parentheses behind them";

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
     writer sets the text in a code span; the closed anchor `<a id>` that \
     the runbook index admits at a line's start is such an element";

pub(super) const IMAGE: &str = "`![` outside a code span and a fenced block; a Markdown document that \
     the word tables read holds no image, whose alternative text and title \
     a page does not show";

pub(super) const TITLE: &str = "a link whose parentheses hold white space, a control character or the \
     line's end ahead of the closing `)`; a Markdown document that the word \
     tables read writes a link as `[text](destination)` on one line, since \
     a page does not show a link's title";

pub(super) const REFERENCE: &str = "a character reference outside a code span and a fenced block, by its form: `&` \
     ahead of a name or of `#` and a number, closed by `;`; a Markdown document that the \
     word tables read writes the character or sets the reference in a code span, since a \
     page shows the character in the reference's place";

pub(super) const SEPARATOR: &str = "a code span over a cell separator of a table's row; a Markdown document that the \
     word tables read writes a `|` of a code span in a table as `\\|`, since a page \
     splits the row into cells ahead of its code spans";

pub(super) const DIVIDED: &str = "a link's parentheses over a cell separator of a table's row; a Markdown document \
     that the word tables read writes a `|` of a link's destination in a table as \
     `\\|`, since a page splits the row into cells ahead of its links and shows the \
     parentheses";

pub(super) const CELLS: &str = "more cells than the delimiter row of its table; a Markdown document that the \
     word tables read gives a table's row at most the cells of that row, since a \
     page drops the cells behind them";

pub(super) struct Fence {
    mark: u8,
    length: usize,
    indent: usize,
}

/// `Above` tracks whether a paragraph is open after the preceding line.
#[derive(Clone, Copy, Default, PartialEq)]
enum Above {
    /// The preceding line is blank, a heading, a thematic break or a fenced block's end, or the
    /// document starts here.
    #[default]
    Closed,
    /// The preceding line holds a paragraph's text.
    Text,
    /// The preceding line is a table's line, a line that [`closed`] ends or a line that
    /// [`Items::coded`] reports.
    Unsure,
}

/// `open` holds the content column of list items that a page holds open at the line, in rising
/// order, counted from behind the last quote mark of `quotes` and the one space that can follow
/// it. `quotes` holds the byte offset of each quote mark that opens the preceding line.
#[derive(Default)]
struct Items {
    quotes: Vec<usize>,
    open: Vec<usize>,
    above: Above,
}

impl Items {
    /// `coded` returns `true` where a page can read the text of `line` as an indented code
    /// block's line, and updates `quotes` and `open` to `line`, a line outside a fenced block.
    ///
    /// Quote marks that differ from the preceding line's close every item, as does a tab ahead
    /// of the text. Text closes each item whose content column lies right of it. A list mark
    /// followed by text opens an item if the mark is a bullet or has number 1, `above` is
    /// `Above::Closed`, the line closes an item, or the mark is inside an item opened on the same
    /// line. The text is code where it stands four or more columns behind its innermost
    /// container, unless `above` is `Above::Text`, the quote marks match the preceding line's
    /// and the line holds no list mark and no further quote mark.
    fn coded(&mut self, line: &str) -> bool {
        let bytes = line.as_bytes();
        let (quotes, at) = quoted(line);
        let moved = quotes != self.quotes;
        if moved {
            self.open.clear();
            self.quotes = quotes;
        }
        if line[at..].trim_matches([' ', '\t']).is_empty() {
            return false;
        }
        let indent = run(&bytes[at..], b' ');
        let kept = self.open.len();
        self.open.retain(|&content| content <= indent);
        let mut free = self.open.len() < kept || self.above == Above::Closed;
        let (mut text, mut column) = (at + indent, indent);
        let mut gap = indent.saturating_sub(self.open.last().copied().unwrap_or(0));
        let (mut marked, mut opening) = (false, true);
        while gap <= 3 && bytes.get(text) != Some(&b'\t') {
            let rest = &line[text..];
            let (width, quote) = match item(rest) {
                _ if rest.starts_with('>') => (1, true),
                Some(width) if !breaks(rest.as_bytes()) => (width, false),
                _ => break,
            };
            let spaces = run(&bytes[text + width..], b' ');
            let behind = bytes.get(text + width + spaces);
            if !quote && behind != Some(&b'\t') && (spaces == 0 || behind.is_none()) {
                break;
            }
            let pad = match (quote, spaces) {
                (true, _) | (false, 5..) => spaces.min(1),
                (false, spaces) => spaces,
            };
            opening &= !quote && (free || mark_interrupts(rest, width));
            if opening {
                self.open.push(column + width + pad);
                free = true;
            }
            marked = true;
            (text, column) = (text + width + spaces, column + width + spaces);
            gap = spaces.saturating_sub(pad);
        }
        if bytes.get(text) == Some(&b'\t') {
            self.open.clear();
            return true;
        }
        let rest = &line[text..];
        let continues = self.above == Above::Text
            && !moved
            && !marked
            && !rest.starts_with('>')
            && content(rest).is_none();
        gap > 3 && !continues
    }
}

/// `shown` returns `Ok` when `text` passes the reader's visibility and delimiter checks, with the
/// byte range of each link destination outside code spans and fenced blocks and of each fence's
/// info string, in rising order. `text` ends its lines with line feeds.
///
/// A table's cell limit is the smallest cell count among the delimiter-shaped lines since the last
/// blank line or fenced block.
///
/// # Errors
///
/// The error is `line {n} holds {form}`, where `n` counts the first refused line from 1 and `form`
/// is the refusal's constant. `shown` reports the first line containing `<!--` before checking
/// other forms. `shown` checks for a leading byte order mark next.
pub(super) fn shown(text: &str) -> Result<Vec<Range<usize>>, String> {
    if let Some(at) = text.find("<!--") {
        return Err(format!(
            "line {} holds `<!--`; a Markdown document that the word tables read holds no HTML \
             comment and no comment opener, inside a fenced block or outside one, so the writer \
             takes it out of the document",
            text[..at].matches('\n').count() + 1
        ));
    }
    if text.starts_with('\u{feff}') {
        return Err(format!("line 1 holds {BOM}"));
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut fence: Option<Fence> = None;
    let mut width: Option<usize> = None;
    let mut brackets = Brackets::default();
    let mut items = Items::default();
    let mut veils = Vec::new();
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
        let coded = items.coded(line);
        if let Some(open) = opens(line).map_err(refused)? {
            let info = open.indent + open.length;
            if info < line.len() {
                veils.push(offset + info..offset + line.len());
            }
            fence = Some(open);
            width = None;
            brackets = Brackets::default();
            items.above = Above::Closed;
            continue;
        }
        let blank = line.trim_matches([' ', '\t']).is_empty();
        let (alone, ruled) = (marks_alone(line), delimiter(line));
        let begins = begins(line);
        let ends = match begins {
            Some(Begins::Quote) => !brackets.quoted || alone,
            Some(Begins::Heading | Begins::Break | Begins::Item) => true,
            None => blank,
        };
        if ends {
            brackets = Brackets::default();
        }
        brackets.quoted |= line
            .bytes()
            .take_while(|byte| CONTAINER.contains(byte))
            .any(|byte| byte == b'>');
        let header = lines.get(index + 1).and_then(|next| delimiter(next));
        let tabled = width.or(header).or(ruled).is_some();
        let (marks, text) = quotes(line, brackets.first.is_none());
        let text = text.trim_start_matches([' ', '\t']);
        let parted = (brackets.coded && !coded)
            || brackets
                .first
                .as_ref()
                .is_some_and(|first| tabled || !continues(text, &marks, first));
        if parted {
            brackets.carried = brackets.open;
        }
        brackets.coded = coded;
        let quoted = !marks.is_empty();
        if parted || (brackets.first.is_none() && !text.is_empty()) {
            brackets.first = Some(marks);
        }
        let spans = spans(line).map_err(refused)?;
        let linked = prose(line, &spans, tabled, &mut brackets).map_err(refused)?;
        veils.extend(
            linked
                .into_iter()
                .map(|found| offset + found.start..offset + found.end),
        );
        if matches!(begins, Some(Begins::Heading | Begins::Break)) {
            brackets = Brackets::default();
        } else if headed(inner(text).as_bytes()) {
            brackets.carried = brackets.open;
        }
        if quoted && closed(text) {
            brackets.first = None;
        }
        items.above = if alone || matches!(begins, Some(Begins::Heading | Begins::Break)) {
            Above::Closed
        } else if coded || tabled || closed(text) {
            Above::Unsure
        } else {
            Above::Text
        };
        if alone {
            width = None;
        } else if let Some(cells) = ruled {
            width = Some(width.map_or(cells, |open| open.min(cells)));
        }
        if let Some(cells) = width.or(header) {
            row(line, &spans, cells).map_err(refused)?;
        }
    }
    Ok(veils)
}

fn run(bytes: &[u8], mark: u8) -> usize {
    bytes.iter().take_while(|&&byte| byte == mark).count()
}

/// A line that ends the paragraph above it on a page, behind at most three spaces.
#[derive(Clone, Copy, PartialEq)]
enum Begins {
    /// An ATX heading, whose own text ends with its line.
    Heading,
    /// A thematic break, which ends with its line.
    Break,
    /// A list item that can interrupt a paragraph.
    Item,
    /// A quote mark. It ends the paragraph where no line of the paragraph above it opens with
    /// one, and a line behind it with no quote mark can continue the quote's paragraph.
    Quote,
}

fn begins(line: &str) -> Option<Begins> {
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 || rest.starts_with('\t') {
        return None;
    }
    let bytes = rest.as_bytes();
    let spaced = |at: usize| matches!(bytes.get(at), Some(b' ' | b'\t'));
    if bytes.first() == Some(&b'>') {
        return Some(Begins::Quote);
    }
    if headed(bytes) {
        return Some(Begins::Heading);
    }
    if breaks(bytes) {
        return Some(Begins::Break);
    }
    let marker = item(rest).filter(|&width| mark_interrupts(rest, width))?;
    (spaced(marker) && !rest[marker..].trim_matches([' ', '\t']).is_empty()).then_some(Begins::Item)
}

fn headed(bytes: &[u8]) -> bool {
    let hashes = run(bytes, b'#');
    (1..=6).contains(&hashes) && matches!(bytes.get(hashes), None | Some(b' ' | b'\t'))
}

/// A thematic break holds three or more of one of `*`, `-` and `_` among blanks and tabs.
fn breaks(bytes: &[u8]) -> bool {
    let mut inked = bytes.iter().filter(|byte| !matches!(byte, b' ' | b'\t'));
    let Some(mark @ (b'*' | b'-' | b'_')) = inked.next() else {
        return false;
    };
    inked.clone().all(|byte| byte == mark) && inked.count() >= 2
}

/// `text` starts with a `width`-byte list mark.
fn mark_interrupts(text: &str, width: usize) -> bool {
    width == 1 || text[..width - 1].trim_start_matches('0') == "1"
}

/// `interrupts` returns `true` when `line` ends the preceding paragraph and starts a new block.
pub(super) fn interrupts(line: &str) -> bool {
    let rest = line.trim_start_matches(' ');
    let alone = item(rest).is_some_and(|mark| rest[mark..].trim_matches([' ', '\t']).is_empty());
    alone || begins(line).is_some() || matches!(opens(line), Ok(Some(_)))
}

/// `marks_alone` returns `true` where a page reads `line` as a blank line of a quote: quote
/// marks, each behind at most three spaces and ahead of at most one space of its own, then
/// blanks and tabs alone.
fn marks_alone(line: &str) -> bool {
    line[quoted(line).1..].trim_matches([' ', '\t']).is_empty()
}

fn quoted(line: &str) -> (Vec<usize>, usize) {
    let bytes = line.as_bytes();
    let (mut at, mut marks) = (0, Vec::new());
    loop {
        let spaces = run(&bytes[at..], b' ');
        if spaces > 3 || bytes.get(at + spaces) != Some(&b'>') {
            return (marks, at);
        }
        marks.push(at + spaces);
        at += spaces + 1;
        at += usize::from(bytes.get(at) == Some(&b' '));
    }
}

fn item(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    match bytes {
        [b'-' | b'*' | b'+', ..] => Some(1),
        _ if (1..=9).contains(&digits) && matches!(bytes.get(digits), Some(b'.' | b')')) => {
            Some(digits + 1)
        }
        _ => None,
    }
}

fn quotes(line: &str, listed: bool) -> (Vec<usize>, &str) {
    let mut rest = line;
    let mut marks = Vec::new();
    loop {
        let mark = rest.trim_start_matches(' ');
        if rest.len() - mark.len() > 3 {
            break;
        }
        if let Some(behind) = mark.strip_prefix('>') {
            marks.push(line.len() - mark.len());
            rest = behind.strip_prefix(' ').unwrap_or(behind);
        } else if let Some(behind) = item(mark)
            .filter(|_| listed && marks.is_empty() && !breaks(mark.as_bytes()))
            .and_then(|length| mark[length..].strip_prefix(' '))
        {
            rest = behind;
        } else {
            break;
        }
    }
    (marks, rest)
}

fn content(text: &str) -> Option<&str> {
    let rest = &text[item(text)?..];
    (rest.is_empty() || rest.starts_with([' ', '\t'])).then(|| rest.trim_start_matches([' ', '\t']))
}

fn inner(text: &str) -> &str {
    let mut rest = text;
    loop {
        if breaks(rest.as_bytes()) {
            return rest;
        }
        if let Some(behind) = content(rest) {
            rest = behind;
        } else if let Some(behind) = rest.strip_prefix('>') {
            rest = behind.trim_start_matches([' ', '\t']);
        } else {
            return rest;
        }
    }
<<<<<<< HEAD
    rest.starts_with('#') || ruled(rest)
}

fn ruled(rest: &str) -> bool {
||||||| merged common ancestors
    let ruled = |mark: u8| {
        rest.bytes()
            .all(|byte| byte == mark || matches!(byte, b' ' | b'\t'))
    };
=======
}

pub(super) fn closed(text: &str) -> bool {
    let rest = inner(text);
    let ruled = |mark: u8| {
        rest.bytes()
            .all(|byte| byte == mark || matches!(byte, b' ' | b'\t'))
    };
>>>>>>> c3a8048656e545897d734f6150d7ac3e873f31c0
    match rest.bytes().next() {
        None => true,
<<<<<<< HEAD
        Some(mark @ (b'=' | b'-' | b'*' | b'_')) => rest
            .bytes()
            .all(|byte| byte == mark || matches!(byte, b' ' | b'\t')),
||||||| merged common ancestors
        None | Some(b'#') => true,
        Some(mark @ (b'=' | b'-' | b'*' | b'_')) => ruled(mark),
=======
        Some(b'#') => headed(rest.as_bytes()),
        Some(mark @ (b'=' | b'-')) => ruled(mark),
        Some(b'*' | b'_') => breaks(rest.as_bytes()),
>>>>>>> c3a8048656e545897d734f6150d7ac3e873f31c0
        Some(_) => false,
    }
}

<<<<<<< HEAD
/// `settles` returns `true` where `text`, a line behind its indentation, leaves no paragraph open
/// on a page. Behind its list and quote marks the line is empty, is a heading as [`begins`] reads
/// one, or starts with `=`, `-`, `*`, or `_` and contains only that mark, spaces, and tabs.
pub(super) fn settles(text: &str) -> bool {
    let mut rest = text;
    loop {
        rest = match (content(rest), rest.strip_prefix('>')) {
            (Some(inner), _) => inner,
            (None, Some(inner)) => inner.trim_start_matches([' ', '\t']),
            (None, None) => break,
        };
    }
    begins(rest) == Some(Begins::Heading) || ruled(rest)
}

fn continues(text: &str, marks: (usize, usize), first: (usize, usize)) -> bool {
    if marks.0 > first.0 || (marks.0 > 0 && marks.1 != first.1) {
        return false;
    }
    !(closed(text) || text.starts_with('>') || content(text).is_some())
||||||| merged common ancestors
fn continues(text: &str, marks: (usize, usize), first: (usize, usize)) -> bool {
    if marks.0 > first.0 || (marks.0 > 0 && marks.1 != first.1) {
        return false;
    }
    !(closed(text) || text.starts_with('>') || content(text).is_some())
=======
fn continues(text: &str, marks: &[usize], first: &[usize]) -> bool {
    first.starts_with(marks) && !(closed(text) || text.starts_with('>') || content(text).is_some())
>>>>>>> c3a8048656e545897d734f6150d7ac3e873f31c0
}

/// `opens` returns the fence that `line`, a line outside a fenced block, opens, and `None` for a
/// line of prose.
pub(super) fn opens(line: &str) -> Result<Option<Fence>, &'static str> {
    let bytes = line.as_bytes();
    let indent = run(bytes, b' ');
    let behind = bytes
        .iter()
        .take_while(|byte| CONTAINER.contains(byte))
        .count();
    let Some(&mark @ (b'`' | b'~')) = bytes.get(behind) else {
        return Ok(None);
    };
    let length = run(&bytes[behind..], mark);
    let info = &line[behind + length..];
    if length < 3 || (mark == b'`' && info.contains('`')) {
        return Ok(None);
    }
    if behind != indent || indent > 3 {
        return Err(BEHIND);
    }
    if length > LONGEST {
        return Err(LONG);
    }
    if info.contains(['&', '\\']) {
        return Err(INFO);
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
pub(super) fn closes(line: &str, open: &Fence) -> Result<bool, &'static str> {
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
                if length > LONGEST {
                    return Err(LONG);
                }
                let from = found.last().map_or(0, |span| span.end);
                if addressed(&line[from..at]) {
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

fn reference(behind: &[u8]) -> bool {
    let Some(end) = behind.iter().position(|&byte| byte == b';') else {
        return false;
    };
    match &behind[..end] {
        [b'#', b'x' | b'X', digits @ ..] => {
            (1..=6).contains(&digits.len()) && digits.iter().all(u8::is_ascii_hexdigit)
        }
        [b'#', digits @ ..] => {
            (1..=7).contains(&digits.len()) && digits.iter().all(u8::is_ascii_digit)
        }
        name => (1..=32).contains(&name.len()) && name.iter().all(u8::is_ascii_alphanumeric),
    }
}

fn addressed(ahead: &str) -> bool {
    let word = ahead.rsplit([' ', '\t']).next().unwrap_or_default();
    let word = word.to_ascii_lowercase();
    ADDRESSES.iter().any(|mark| word.contains(mark))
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

/// `open` counts unmatched, unescaped `[` outside code in the paragraph. The earliest `dead` of
/// them precede a link, so a `]` matching one of those openers acts as a literal bracket.
/// `quoted` is set once a line of the paragraph holds a quote mark among the marks that open it,
/// behind a list mark as well. The reader ends a paragraph at a blank line, at a fenced block and
/// at a line that [`begins`] a block. A page ends it at each of these, so the reader counts no
/// fewer openers than a page.
/// A `[` that opens while a dead opener stands sets `fresh`, and a link that closes clears it.
/// A page can read a `](` that closes a dead opener behind such a `[` as a link, so `prose`
/// refuses that `](`.
#[derive(Default)]
struct Brackets {
    open: usize,
    dead: usize,
    carried: usize,
    fresh: bool,
    quoted: bool,
    coded: bool,
    first: Option<Vec<usize>>,
}

/// For a line outside a fenced block, `prose` returns the byte range of each link's destination:
/// the text between `](` and the closing `)`, where `]` matches a `[` in `brackets` that opens
/// a link. Each other `](` stays prose.
fn prose(
    line: &str,
    spans: &[Range<usize>],
    tabled: bool,
    brackets: &mut Brackets,
) -> Result<Vec<Range<usize>>, &'static str> {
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
    let mut spans = spans.iter().peekable();
    let (mut at, mut from) = (0, 0);
    while at < bytes.len() {
        while spans.peek().is_some_and(|span| span.end <= at) {
            spans.next();
        }
        if let Some(span) = spans.peek()
            && span.start <= at
        {
            at = span.end;
            from = at;
            continue;
        }
        match (bytes[at], bytes.get(at + 1)) {
            (b'<', Some(next)) if !matches!(next, b' ' | b'\t') => {
                return Err(HTML);
            }
            (b'!', Some(b'[')) => {
                return Err(IMAGE);
            }
            (b'$', _) => {
                return Err(MATH);
            }
            (b'&', _) if !escaped(bytes, at) && reference(&bytes[at + 1..]) => {
                return Err(REFERENCE);
            }
            (b'|', _) if tabled && separates(bytes, at) => brackets.carried = brackets.open,
            (b'[', _) if !escaped(bytes, at) => {
                if addressed(&line[from..at]) {
                    return Err(SWALLOWED);
                }
                brackets.fresh |= brackets.dead > 0;
                brackets.open += 1;
            }
            (b']', next) if brackets.open > 0 && !escaped(bytes, at) => {
                brackets.open -= 1;
                if brackets.open < brackets.carried {
                    if next == Some(&b'(') {
                        return Err(CARRIED);
                    }
                    brackets.carried = brackets.open;
                }
                if brackets.open < brackets.dead {
                    if brackets.fresh && next == Some(&b'(') {
                        return Err(REOPENED);
                    }
                    brackets.dead = brackets.open;
                } else if next == Some(&b'(') {
                    if brackets.coded {
                        return Err(CODED);
                    }
                    let close = destination(line, at + 2)?;
                    if tabled && (at + 2..close).any(|at| separates(bytes, at)) {
                        return Err(DIVIDED);
                    }
                    let inside = &bytes[at + 2..close];
                    let opener = |at: usize| inside[at] == b'[' && !escaped(inside, at);
                    for (form, held) in [
                        (TICK, inside.contains(&b'`')),
                        (HTML, inside.contains(&b'<')),
                        (MATH, inside.contains(&b'$')),
                        (IMAGE, inside.windows(2).any(|pair| pair == b"![")),
                        (OPENER, (0..inside.len()).any(opener)),
                    ] {
                        if held {
                            return Err(form);
                        }
                    }
                    destinations.push(at + 2..close);
                    brackets.dead = brackets.open;
                    brackets.fresh = false;
                    at = close;
                    from = close + 1;
                }
            }
            _ => {}
        }
        at += 1;
    }
    Ok(destinations)
}

/// `destination` returns the position of the `)` matching the link's opening `(` before `at`.
fn destination(line: &str, at: usize) -> Result<usize, &'static str> {
    let inside = readiness::enclosed(&line[at..]);
    let close = at + inside.len();
    if close == line.len() || inside.bytes().any(|byte| byte <= b' ' || byte == 0x7f) {
        return Err(TITLE);
    }
    if depth(inside) > DEEPEST {
        return Err(DEEP);
    }
    Ok(close)
}

fn depth(inside: &str) -> usize {
    let bytes = inside.as_bytes();
    let (mut open, mut deepest, mut at) = (0usize, 0usize, 0);
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'\\' if bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation) => at += 1,
            b'(' => {
                open += 1;
                deepest = deepest.max(open);
            }
            b')' => open = open.saturating_sub(1),
            _ => {}
        }
        at += 1;
    }
    deepest
}

fn row_of(line: &str) -> &str {
    line.trim_start_matches([' ', '\t', '>'])
        .trim_end_matches([' ', '\t', '\x0b', '\x0c'])
}

fn delimiter(line: &str) -> Option<usize> {
    let row = row_of(line);
    let marks = |byte: u8| matches!(byte, b'|' | b'-' | b':' | b' ' | b'\t' | 0x0b | 0x0c);
    (row.contains('-') && line.contains(['|', ':', '\x0b', '\x0c']) && row.bytes().all(marks))
        .then(|| cells(row).len())
}

/// A backslash makes an immediately following `|` part of the cell text. Every other `|` separates
/// cells.
fn separates(bytes: &[u8], at: usize) -> bool {
    bytes[at] == b'|' && (at == 0 || bytes[at - 1] != b'\\')
}

/// `cells` returns the byte range of each cell of `row`: the row split at each `|` that
/// [`separates`]. A separating `|` at either end of `row` bounds only the adjacent cell.
pub(super) fn cells(row: &str) -> Vec<Range<usize>> {
    let bytes = row.as_bytes();
    let mut cells = Vec::new();
    let mut start = 0;
    for at in (0..bytes.len()).filter(|&at| separates(bytes, at)) {
        if at > 0 {
            cells.push(start..at);
        }
        start = at + 1;
    }
    if start < bytes.len() || cells.is_empty() {
        cells.push(start..bytes.len());
    }
    cells
}

fn row(line: &str, spans: &[Range<usize>], width: usize) -> Result<(), &'static str> {
    let bytes = line.as_bytes();
    if spans
        .iter()
        .any(|span| span.clone().any(|at| separates(bytes, at)))
    {
        return Err(SEPARATOR);
    }
    if cells(row_of(line)).len() > width {
        return Err(CELLS);
    }
    Ok(())
}
