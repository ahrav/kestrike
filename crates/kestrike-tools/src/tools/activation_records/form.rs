//! The one pass that holds a runbook to its strict form, line by line.
//!
//! [`Form::class`] takes a text's lines in order, gives each exactly one class ([`Line`]) and
//! holds the line's text to the inline rows of the form. The form is the table of `form.md`,
//! which [`super::runbook`] documents, and each refusal here names the construct of the row it
//! applies.

use std::collections::BTreeSet;

use crate::readiness::{EFFECT, HEADER};

/// The head of the header table.
const HEAD: &str = HEADER[0];

/// The name of the header table's row that holds the runbook's revision.
pub(super) const REVISION: &str = "Revision";

/// The label of the item that states a step's effect.
pub(super) const EFFECT_ITEM: &str = "Effect";

const BRACKET: &str = "a `[` or a `]` that is no part of an inline link `[text](destination)` \
                       with plain text and a destination of letters, digits, `.`, `-`, `/` and \
                       `#` alone";
const UNDELIMITED: &str = "a table's head with no delimiter line of `---` cells behind it";
const MARGIN: &str = "a list marker at the margin that opens no item line `- **Label:** text` \
                      of a step";
const BAR: &str = "a `|` outside a table ahead of the first step and outside a code span";

/// The class of one line of a runbook in the strict form. Every line has exactly one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Line<'a> {
    /// A line of no character.
    Empty,
    /// Line 1: `# ` and the runbook's title.
    Title,
    /// A line of a table ahead of the first step. A row of the header table that the reader
    /// reads carries its name and its content, which the form holds to plain text.
    Table(Option<(&'a str, &'a str)>),
    /// A paragraph line at the margin, between the header table and the first step.
    Paragraph,
    /// A step's heading, with its title.
    Heading(&'a str),
    /// An item line of a step, `- **Label:** text`, with its label and its text.
    Item(&'a str, &'a str),
    /// A further line of an item, with its text behind its indent and its list marker.
    Further(&'a str),
}

/// The part of a runbook a line stands in. The parts follow each other in this order.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Part {
    /// Line 1.
    #[default]
    Title,
    /// From line 2 through the header table.
    Header,
    /// Behind the header table and ahead of the first step.
    Lead,
    /// From the first step's heading on.
    Steps,
}

/// A table that stands open: the count of its head's cells and the count of its lines so far.
struct Table {
    cells: usize,
    lines: usize,
}

/// An item that stands open in a step: the indent its text stands at, counted in blanks, and,
/// for a numbered item, its number.
struct Open {
    column: usize,
    number: Option<u64>,
}

/// `marker` reads the list marker that `text` opens with, as the word ahead of its first blank:
/// none, `- ` with the text behind it, or `N. ` with its number and the text behind it. The
/// form's two markers stand with one blank and their text behind them, and a number is written
/// as a page reads one, with at most nine digits, and here without a leading zero.
///
/// # Errors
///
/// `marker` returns the construct of a marker the form holds no item under.
fn marker(text: &str) -> Result<Option<(Option<u64>, &str)>, &'static str> {
    let (word, rest) = text.split_once(' ').unwrap_or((text, ""));
    let numbered = |close: char| {
        let digits = word.strip_suffix(close)?;
        let plain = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
        plain.then_some(digits)
    };
    let digits = match word {
        "-" => None,
        "+" | "*" => return Err("the list marker `+` or `*`"),
        _ if numbered(')').is_some() => return Err("the list marker `N)`"),
        _ => match numbered('.') {
            Some(digits) => Some(digits),
            None => return Ok(None),
        },
    };
    if rest.is_empty() || rest.starts_with(' ') {
        return Err("a list marker with other than one blank and its text behind it");
    }
    let Some(digits) = digits else {
        return Ok(Some((None, rest)));
    };
    let written = digits.len() <= 9 && !digits.starts_with('0');
    match digits.parse().ok().filter(|_| written) {
        Some(number) => Ok(Some((Some(number), rest))),
        None => Err("a list number with a leading zero or more than nine digits"),
    }
}

/// `characters` refuses the first byte of `line` that no line of the form holds, in a code
/// span too, a blank at the line's end, and a text that holds `-`, `=`, `*` or `_` alone, or
/// `-` and `:` alone: every line that underlines a heading, draws a rule or delimits a table
/// with no vertical bar is such a line, and the form refuses each of them, whatever a page
/// makes of it.
fn characters(line: &str) -> Result<(), String> {
    for byte in line.bytes() {
        match byte {
            b'\t' => return Err("a tab".to_owned()),
            b' '..=b'~' => {}
            _ => return Err("a byte outside printable ASCII".to_owned()),
        }
    }
    if line.ends_with(' ') {
        return Err("a blank at the line's end".to_owned());
    }
    let alone = |marks: &[u8]| {
        line.bytes()
            .all(|byte| byte == b' ' || marks.contains(&byte))
    };
    if !line.is_empty() && (alone(b"-:") || alone(b"=") || alone(b"*") || alone(b"_")) {
        return Err(
            "a line of `-`, `=`, `*` or `_` alone, or of `-` and `:` alone, at a line's \
                    start or behind a list marker"
                .to_owned(),
        );
    }
    Ok(())
}

/// `coded` is whether `behind`, the text behind a colon, goes on as a short code `:name:`: one
/// or more of lowercase letters, digits, `_`, `+` and `-`, and a second colon. A renderer can
/// show such a name as a pictograph, whatever the name.
fn coded(behind: &str) -> bool {
    let lettered =
        |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_+-".contains(&byte);
    let name = behind.split_once(':').map(|(name, _)| name);
    name.is_some_and(|name| !name.is_empty() && name.bytes().all(lettered))
}

/// `inline` holds `text`, one line's text or one cell's, to the inline rows of the form. `link`
/// is whether a link's text stands open: at the text's start as the line above left it, and at
/// its end as this text leaves it.
fn inline(text: &str, link: &mut bool) -> Result<(), String> {
    let bytes = text.as_bytes();
    // A blank, or the text's start or end, stands at `side`.
    let spaced = |side: Option<u8>| side.is_none_or(|byte| byte == b' ');
    // A blank, a mark, or the text's start or end, stands at `side`.
    let edge = |side: Option<u8>| side.is_none_or(|byte| !byte.is_ascii_alphanumeric());
    let (mut at, mut strong) = (0, false);
    while let Some(&byte) = bytes.get(at) {
        let ahead = at.checked_sub(1).map(|ahead| bytes[ahead]);
        match byte {
            b'`' => {
                let Some(length) = text[at + 1..].find('`') else {
                    return Err("a backtick that no second one on its line closes".to_owned());
                };
                let span = &text[at + 1..at + 1 + length];
                at += length + 2;
                if span.is_empty() || bytes.get(at) == Some(&b'`') {
                    return Err("two backticks in a row".to_owned());
                }
                if *link || span.starts_with(' ') || span.ends_with(' ') {
                    return Err(
                        "a code span in a link's text, or one whose text opens or ends \
                                with a blank"
                            .to_owned(),
                    );
                }
                continue;
            }
            b'*' => {
                let run = bytes[at..].iter().take_while(|byte| **byte == b'*').count();
                let behind = bytes.get(at + run).copied();
                // The pair that opens strong text stands behind a blank or a mark and ahead
                // of its text, and the pair that closes it the other way around.
                let fits = match strong {
                    false => edge(ahead) && !spaced(behind),
                    true => !spaced(ahead) && edge(behind),
                };
                if run != 2 || !fits || *link {
                    return Err(
                        "a `*` that is no part of strong text `**text**`, each pair against \
                         its text and against no letter or digit outside it"
                            .to_owned(),
                    );
                }
                (at, strong) = (at + 2, !strong);
                continue;
            }
            b'[' if !*link => *link = true,
            b']' if *link => {
                let behind = text[at + 1..].strip_prefix('(');
                let named = |name: &&str| {
                    let lettered =
                        |byte: u8| byte.is_ascii_alphanumeric() || b"./#-".contains(&byte);
                    !name.is_empty() && name.bytes().all(lettered)
                };
                let destination = behind.and_then(|behind| behind.split_once(')'));
                let Some((name, _)) = destination.filter(|(name, _)| named(name)) else {
                    return Err(BRACKET.to_owned());
                };
                if name.contains("www.") {
                    return Err("`www.` outside a code span".to_owned());
                }
                (at, *link) = (at + name.len() + 3, false);
                continue;
            }
            b'[' | b']' => return Err(BRACKET.to_owned()),
            b' ' if ahead == Some(b' ') => {
                return Err("two blanks in a row outside a code span".to_owned());
            }
            b'=' | b'_' | b'{' | b'}' | b'$' | b'%' | b'@' => {
                return Err(format!("`{}` outside a code span", char::from(byte)));
            }
            // A code span's text is read as it stands, and a mark is refused outside one.
            b'\\' | b'&' | b'<' | b'>' | b'~' | b'!' | b'?' => {
                return Err(format!(
                    "the mark `{}` outside a code span",
                    char::from(byte)
                ));
            }
            // A caret opens a footnote directly behind a `[`, and is text everywhere else.
            b'^' if ahead == Some(b'[') => {
                return Err("a `^` directly behind a `[`, which opens a footnote".to_owned());
            }
            b'|' => return Err(BAR.to_owned()),
            b':' if text[at..].starts_with("://") => {
                return Err("`://` outside a code span".to_owned());
            }
            b':' if coded(&text[at + 1..]) => {
                return Err("a short code `:name:` outside a code span".to_owned());
            }
            b'w' if text[at..].starts_with("www.") => {
                return Err("`www.` outside a code span".to_owned());
            }
            _ => {}
        }
        at += 1;
    }
    if strong {
        return Err("a `**` that no second one on its line closes".to_owned());
    }
    Ok(())
}

/// `whole` holds `text` to the inline rows as a text that no further line goes on with.
fn whole(text: &str) -> Result<(), String> {
    let mut link = false;
    inline(text, &mut link)?;
    if link {
        Err(BRACKET.to_owned())
    } else {
        Ok(())
    }
}

/// `plain` holds `text`, a text of `place` that the reader reads, to no markup: no code span,
/// no strong text and no link.
fn plain(text: &str, place: &str) -> Result<(), String> {
    if text.contains(['`', '*', '[', ']']) {
        return Err(format!(
            "markup in {place}, which holds no backtick, `*`, `[` or `]`"
        ));
    }
    whole(text)
}

/// `headed` holds a heading's text to plain text with no `#`, so that a page drops no closing
/// hashes from it.
fn headed(title: &str) -> Result<(), String> {
    if title.starts_with(' ') || title.contains('#') {
        return Err("a heading whose text opens with a blank or holds a `#`".to_owned());
    }
    plain(title, "a heading")
}

/// `cells` is the text of each cell of the table line `line`, which reads `| cell | cell |`:
/// it opens and closes with a `|` and holds text in each cell, with one blank between that
/// text and the `|` each side of it.
fn cells(line: &str) -> Result<Vec<&str>, String> {
    let inner = line
        .strip_prefix("| ")
        .and_then(|line| line.strip_suffix(" |"));
    let cells: Vec<&str> = inner.map_or(Vec::new(), |inner| inner.split(" | ").collect());
    let filled = |cell: &&str| {
        !(cell.is_empty() || cell.starts_with(' ') || cell.ends_with(' ') || cell.contains('|'))
    };
    if cells.is_empty() || !cells.iter().all(filled) {
        return Err(
            "a table line that is no `| cell | cell |`, with text in each cell and one blank \
             between that text and the `|` each side of it"
                .to_owned(),
        );
    }
    Ok(cells)
}

/// The state of one pass over a runbook's lines: what the form says of more than one line.
/// [`Form::class`] takes each line in order, and an empty line behind the last for the text's
/// end.
#[derive(Default)]
pub(super) struct Form {
    part: Part,
    /// Whether the line above is empty.
    blank: bool,
    table: Option<Table>,
    /// The names of the header table's rows, each in lowercase.
    rows: BTreeSet<String>,
    steps: u64,
    /// The labels of the step's items, each in lowercase.
    labels: BTreeSet<String>,
    open: Vec<Open>,
    /// Whether the open item is an Effect item, which is one line.
    effect: bool,
    /// Whether a link's text stands open at the end of the line above.
    link: bool,
}

impl Form {
    /// `class` is the class of `line`, the next line of the text.
    ///
    /// # Errors
    ///
    /// `class` returns the construct of the form's table that refuses the line, in words that
    /// follow `line N: `.
    pub(super) fn class<'a>(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        let class = match self.part {
            Part::Title => self.title(line)?,
            _ if line.is_empty() => self.empty()?,
            _ => self.filled(line)?,
        };
        self.blank = line.is_empty();
        Ok(class)
    }

    /// `ends_paragraph` refuses a link's text that the paragraph above leaves open, at a line
    /// that is no further line of that paragraph.
    fn ends_paragraph(&self) -> Result<(), String> {
        let open = || "a link's text that its paragraph does not close".to_owned();
        (!self.link).then_some(()).ok_or_else(open)
    }

    fn title<'a>(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        characters(line)?;
        let title = line.strip_prefix("# ");
        headed(title.ok_or("a first line that is no `# ` and the runbook's title")?)?;
        self.part = Part::Header;
        Ok(Line::Title)
    }

    /// An empty line ends the table above it, and the header table's end opens the lead.
    fn empty<'a>(&mut self) -> Result<Line<'a>, String> {
        self.ends_paragraph()?;
        if let Some(table) = self.table.take() {
            if table.lines < 2 {
                return Err(UNDELIMITED.to_owned());
            }
            if self.part == Part::Header {
                self.part = Part::Lead;
            }
        }
        Ok(Line::Empty)
    }

    fn filled<'a>(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        let tabled = line.starts_with('|') && self.part != Part::Steps;
        // A page reads a line of text behind a table's row as a row of it, and ends the table
        // at an empty line or where another block starts: the form takes the empty line alone.
        if self.table.is_some() && !tabled {
            return Err("a line behind a table that is neither empty nor a line of it".to_owned());
        }
        characters(line)?;
        if tabled {
            return self.tabled(line);
        }
        // A line that opens with a bar is a table's line on a page, and a step holds none.
        if line.starts_with('|') {
            return Err(BAR.to_owned());
        }
        if self.part == Part::Header {
            return Err(format!(
                "a line ahead of the header table that is neither empty nor its head `{HEAD}`"
            ));
        }
        let text = line.trim_start_matches(' ');
        match (self.part, line.len() - text.len()) {
            _ if text.starts_with('#') => self.heading(line),
            (Part::Steps, 0) => self.item(line),
            (Part::Steps, indent) => self.further(indent, text),
            (_, 0) => self.paragraph(line),
            _ => Err("an indented line outside a step's item".to_owned()),
        }
    }

    /// A table's first line is its head, its second its delimiter, and each line behind them a
    /// row of the head's count of cells. The first table is the header table.
    fn tabled<'a>(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        self.ends_paragraph()?;
        let (cells, header) = (cells(line)?, self.part == Part::Header);
        let Some(table) = &mut self.table else {
            if !self.blank {
                return Err("a table with no empty line ahead of it".to_owned());
            }
            // The header table alone stands under its head, and a later table's head is plain,
            // so a page shows no second table under a head that reads as the header table's.
            match (header, line == HEAD) {
                (true, false) => return Err(format!("a header table whose head is no `{HEAD}`")),
                (false, true) => return Err(format!("a later table under the head `{HEAD}`")),
                _ => {}
            }
            cells
                .iter()
                .try_for_each(|cell| plain(cell, "a table's head"))?;
            let (cells, lines) = (cells.len(), 1);
            // The table extension's reference renderer opens no table of more columns.
            if cells > usize::from(u16::MAX) {
                return Err("a table's head of more than 65535 cells".to_owned());
            }
            self.table = Some(Table { cells, lines });
            return Ok(Line::Table(None));
        };
        table.lines += 1;
        if cells.len() != table.cells {
            let (found, head) = (cells.len(), table.cells);
            return Err(format!(
                "a table line of another count of cells than its head's: {found} for {head}"
            ));
        }
        if table.lines == 2 {
            let delimiter = cells.iter().all(|cell| *cell == "---");
            return delimiter
                .then_some(Line::Table(None))
                .ok_or_else(|| UNDELIMITED.to_owned());
        }
        match (header, &cells[..]) {
            (true, &[name, content]) => {
                plain(name, "a header row's name")?;
                // A name stands once, a letter's case set aside: a page shows `revision` beside
                // `Revision` as two rows of one name. The set holds each name in lowercase, so
                // that one lookup answers.
                if !self.rows.insert(name.to_ascii_lowercase()) {
                    return Err(format!("a header row's name a second time, `{name}`"));
                }
                if name == REVISION || name == EFFECT {
                    plain(content, "a header row the reader reads")?;
                    return Ok(Line::Table(Some((name, content))));
                }
                whole(content)?;
                Ok(Line::Table(None))
            }
            _ => {
                cells.iter().try_for_each(|cell| whole(cell))?;
                Ok(Line::Table(None))
            }
        }
    }

    /// A line that opens with `#` behind line 1 is the heading of the next step.
    fn heading<'a>(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        self.ends_paragraph()?;
        let number = self.steps + 1;
        let lead = format!("### Step {number}: ");
        let title = line.strip_prefix(&lead).ok_or_else(|| {
            format!(
                "a line that opens with `#` and is neither line 1 nor `{lead}Title` at column \
                 1, the next step's heading"
            )
        })?;
        headed(title)?;
        (self.part, self.steps, self.effect) = (Part::Steps, number, false);
        self.labels.clear();
        self.open.clear();
        Ok(Line::Heading(title))
    }

    fn paragraph<'a>(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        if marker(line)?.is_some() {
            return Err(MARGIN.to_owned());
        }
        inline(line, &mut self.link)?;
        Ok(Line::Paragraph)
    }

    /// A line at a step's margin is an item line, `- **Label:** text`, whose label the step
    /// holds once, a letter's case set aside. An Effect item is one line of capitals, digits,
    /// `-`, `,` and blanks.
    fn item<'a>(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        self.ends_paragraph()?;
        let named = |(label, text): &(&str, &str)| {
            let lettered = |byte: u8| byte.is_ascii_alphanumeric() || b" -".contains(&byte);
            let opened = label.starts_with(|first: char| first.is_ascii_alphabetic());
            opened && label.bytes().all(lettered) && !label.ends_with(' ') && !text.starts_with(' ')
        };
        let parts = line.strip_prefix("- **");
        let parts = parts.and_then(|rest| rest.split_once(":** "));
        let Some((label, text)) = parts.filter(named) else {
            let construct = match marker(line)? {
                Some(_) => MARGIN,
                None => "a line at the margin of a step that is no item line `- **Label:** text`",
            };
            return Err(construct.to_owned());
        };
        if !self.labels.insert(label.to_ascii_lowercase()) {
            return Err(format!("a label a second time in its step, `{label}`"));
        }
        self.effect = label == EFFECT_ITEM;
        let worded =
            |byte: u8| byte.is_ascii_uppercase() || byte.is_ascii_digit() || b"-, ".contains(&byte);
        if self.effect && !text.bytes().all(worded) {
            return Err(
                "an Effect item that holds other than capitals, digits, `-`, `,` and blanks"
                    .to_owned(),
            );
        }
        // A label and an Effect item hold no mark of the inline rows but two blanks in a row.
        whole(label)?;
        inline(text, &mut self.link)?;
        self.open.clear();
        self.open.push(Open {
            column: 2,
            number: None,
        });
        Ok(Line::Item(label, text))
    }

    /// A further line of an item stands at the indent of an open item's text, counted in
    /// blanks, as the rows of a list item and of a further line state. A line of text closes
    /// the items right of the indent it stands at, and a nested marker opens an item of that
    /// indent's item.
    fn further<'a>(&mut self, indent: usize, text: &'a str) -> Result<Line<'a>, String> {
        let Some(innermost) = self.open.last().map(|open| open.column) else {
            return Err("a line of a step ahead of its first item".to_owned());
        };
        if self.effect {
            return Err("a further line of an Effect item, which is one line".to_owned());
        }
        let owner = self.open.iter().position(|open| open.column == indent);
        let Some((number, rest)) = marker(text)? else {
            let owner = owner.filter(|_| self.blank || indent == innermost);
            let Some(owner) = owner else {
                return Err(match self.blank {
                    true => format!(
                        "a line behind an empty line at an indent of {indent}, where no open \
                         item's text stands"
                    ),
                    false => format!(
                        "a further line at an indent of {indent}, where the text above it \
                         stands at {innermost}"
                    ),
                });
            };
            self.open.truncate(owner + 1);
            inline(text, &mut self.link)?;
            return Ok(Line::Further(text));
        };
        self.ends_paragraph()?;
        let Some(owner) = owner else {
            return Err(format!(
                "a list marker at an indent of {indent}, where no open item's text stands"
            ));
        };
        let ahead = self.open.get(owner + 1).and_then(|open| open.number);
        // A number holds nine digits at the most, so the count goes on with no overflow.
        if number.is_some_and(|number| number != ahead.unwrap_or(0) + 1) {
            return Err("a numbered item that does not count on from 1 in its list".to_owned());
        }
        // The text behind a marker opens the item's first block, as a line's own text does.
        if rest.starts_with('#') || !matches!(marker(rest), Ok(None)) {
            return Err("a heading or a second list marker behind a list marker".to_owned());
        }
        characters(rest)?;
        self.open.truncate(owner + 1);
        self.open.push(Open {
            column: indent + text.len() - rest.len(),
            number,
        });
        inline(rest, &mut self.link)?;
        Ok(Line::Further(rest))
    }
}
