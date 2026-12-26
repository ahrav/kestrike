//! The pass that holds a runbook to its one strict form, line by line.
//!
//! [`Pass::class`] takes a text's lines in order, gives each exactly one class ([`Line`]) and
//! holds the line's text to the inline rows of the form. The form is the table of
//! [`super::runbook`], and each refusal here names the construct of the row it applies. The pass
//! keeps what the form says of more than one line: the part of the text a line stands in, the
//! table that stands open with its count of cells, the names of the header table's rows, the
//! count of steps, the labels of a step's items, the items that stand open with the column their
//! text stands at, and a link's text that a line leaves open.

use std::collections::BTreeSet;

use crate::readiness::EFFECT;

/// The head of the header table.
const HEAD: &str = "| Row | Content |";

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

/// The class of one line of a runbook in the strict form. Every line has exactly one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Line<'a> {
    /// A line of no character.
    Empty,
    /// Line 1: `# ` and the runbook's title.
    Title,
    /// A line of a table ahead of the first step. A row of the header table carries its name
    /// and its content.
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

/// A table that stands open: the count of its head's cells, the count of its lines so far and
/// whether it is the header table.
struct Table {
    cells: usize,
    lines: usize,
    header: bool,
}

/// An item that stands open in a step: the column its text stands at and, for a numbered item,
/// its number.
struct Open {
    column: usize,
    number: Option<u64>,
}

/// What a line of text opens with where it stands first on its line.
enum Marker<'a> {
    None,
    /// `- ` and the text behind it.
    Bullet(&'a str),
    /// `N. ` with its number and the text behind it.
    Numbered(u64, &'a str),
    /// A marker the form holds no item under, by its construct.
    Refused(&'static str),
}

/// `marker` reads the list marker that `text` opens with: `-`, `+`, `*`, or a number with `.`
/// or `)` behind it, as the word ahead of the first blank. The form's two markers stand with
/// one blank and their text behind them, and a number is written as a page reads one: with at
/// most nine digits, and here without a leading zero.
fn marker(text: &str) -> Marker<'_> {
    let (word, rest) = text.split_once(' ').unwrap_or((text, ""));
    let numbered = |close: char| {
        let digits = word.strip_suffix(close)?;
        let plain = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
        plain.then_some(digits)
    };
    let number = match word {
        "-" => None,
        "+" | "*" => return Marker::Refused("the list marker `+` or `*`"),
        _ if numbered(')').is_some() => return Marker::Refused("the list marker `N)`"),
        _ => match numbered('.') {
            Some(digits) => Some(digits),
            None => return Marker::None,
        },
    };
    if rest.is_empty() || rest.starts_with(' ') {
        return Marker::Refused("a list marker with other than one blank and its text behind it");
    }
    let counted = |digits: &str| {
        let written = digits.len() <= 9 && !digits.starts_with('0');
        digits.parse().ok().filter(|_| written)
    };
    match number.map(counted) {
        None => Marker::Bullet(rest),
        Some(Some(number)) => Marker::Numbered(number, rest),
        Some(None) => Marker::Refused("a list number with a leading zero or more than nine digits"),
    }
}

/// `characters` refuses the first byte of `line` that no line of the form holds, a blank at the
/// line's end, and a line that holds `-`, `=`, `*` or `_` alone. `tabled` is whether the line
/// is a table's, which holds `|`.
fn characters(line: &str, tabled: bool) -> Result<(), String> {
    for byte in line.bytes() {
        match byte {
            b'\t' => return Err("a tab".to_owned()),
            b'\\' | b'&' | b'<' | b'>' | b'~' | b'!' | b'?' | b'@' | b'^' => {
                return Err(format!("the mark `{}`", char::from(byte)));
            }
            b'|' if !tabled => {
                return Err("a `|` outside a table ahead of the first step".to_owned());
            }
            b' '..=b'~' => {}
            _ => return Err("a byte outside printable ASCII".to_owned()),
        }
    }
    if line.ends_with(' ') {
        return Err("a blank at the line's end".to_owned());
    }
    let mut marks = line.bytes().filter(|byte| *byte != b' ');
    match marks.next() {
        Some(first) if b"-=*_".contains(&first) && marks.all(|byte| byte == first) => {
            Err("a line of `-`, `=`, `*` or `_` alone".to_owned())
        }
        _ => Ok(()),
    }
}

/// `inline` holds `text`, one line's text or one cell's, to the inline rows of the form. `link`
/// is whether a link's text stands open: at the text's start as the line above left it, and at
/// its end as this text leaves it.
fn inline(text: &str, link: &mut bool) -> Result<(), String> {
    let bytes = text.as_bytes();
    // A blank, or the text's start or end, stands at `side`.
    let spaced = |side: Option<u8>| side.is_none_or(|byte| byte == b' ');
    // A blank, a punctuation mark, or the text's start or end, stands at `side`.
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
                    return Err("a `*` that is no part of strong text `**text**`".to_owned());
                }
                (at, strong) = (at + 2, !strong);
                continue;
            }
            b'[' if !*link && !spaced(bytes.get(at + 1).copied()) => *link = true,
            b']' if *link && !spaced(ahead) => {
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
                (at, *link) = (at + name.len() + 3, false);
                continue;
            }
            b'[' | b']' => return Err(BRACKET.to_owned()),
            b'=' | b'_' | b'{' | b'}' | b'$' | b'%' => {
                return Err(format!("`{}` outside a code span", char::from(byte)));
            }
            b':' if text[at..].starts_with("://") => {
                return Err("`://` outside a code span".to_owned());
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
    if title.is_empty() || title.starts_with(' ') || title.contains('#') {
        return Err("a heading whose text is empty, opens with a blank or holds a `#`".to_owned());
    }
    plain(title, "a heading")
}

/// `cells` is the text of each cell of the table line `line`, which reads `| cell | cell |`
/// with one blank each side of each `|` and text in each cell.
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
            "a table line that is no `| cell | cell |`, one blank each side of each `|` and \
             text in each cell"
                .to_owned(),
        );
    }
    Ok(cells)
}

/// The pass over one runbook's lines. [`Pass::class`] takes each line in order, and
/// [`Pass::end`] the text's end.
#[derive(Default)]
pub(super) struct Pass<'a> {
    part: Part,
    /// Whether the line above is empty.
    blank: bool,
    table: Option<Table>,
    rows: BTreeSet<&'a str>,
    steps: u64,
    labels: BTreeSet<&'a str>,
    open: Vec<Open>,
    /// Whether the open item is an Effect item, which is one line.
    effect: bool,
    /// Whether a link's text stands open at the end of the line above.
    link: bool,
}

impl<'a> Pass<'a> {
    /// `class` is the class of `line`, the next line of the text.
    ///
    /// # Errors
    ///
    /// `class` returns the construct of the form's table that refuses the line, in words that
    /// follow `line N: `.
    pub(super) fn class(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        let class = match self.part {
            Part::Title => self.title(line)?,
            _ if line.is_empty() => self.empty()?,
            _ => self.filled(line)?,
        };
        self.blank = line.is_empty();
        Ok(class)
    }

    /// `end` refuses a text whose last line leaves a link's text or a table's head open, or
    /// that ends ahead of its header table.
    pub(super) fn end(&self) -> Result<(), String> {
        match &self.table {
            _ if self.link => Err(BRACKET.to_owned()),
            Some(table) if table.lines < 2 => Err(UNDELIMITED.to_owned()),
            None if matches!(self.part, Part::Title | Part::Header) => {
                Err("a text that ends ahead of its header table".to_owned())
            }
            _ => Ok(()),
        }
    }

    /// `closed` refuses a line that is no further line of the paragraph above it where that
    /// paragraph left a link's text open.
    fn closed(&self) -> Result<(), String> {
        if self.link {
            return Err(
                "a link's text that the line above opens and its paragraph does not \
                        close"
                    .to_owned(),
            );
        }
        Ok(())
    }

    fn title(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        characters(line, false)?;
        let title = line.strip_prefix("# ");
        headed(title.ok_or("a first line that is no `# ` and the runbook's title")?)?;
        self.part = Part::Header;
        Ok(Line::Title)
    }

    /// An empty line ends the table above it, and the header table's end opens the lead.
    fn empty(&mut self) -> Result<Line<'a>, String> {
        self.closed()?;
        if let Some(table) = self.table.take() {
            if table.lines < 2 {
                return Err(UNDELIMITED.to_owned());
            }
            if table.header {
                self.part = Part::Lead;
            }
        }
        Ok(Line::Empty)
    }

    fn filled(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        let tabled = line.starts_with('|') && self.part != Part::Steps;
        // A page reads each line behind a table's row as a row of it, up to an empty line.
        if self.table.is_some() && !tabled {
            return Err("a line behind a table that is neither empty nor a line of it".to_owned());
        }
        characters(line, tabled)?;
        let text = line.trim_start_matches(' ');
        let indent = line.len() - text.len();
        if tabled {
            return self.tabled(line);
        }
        if self.part == Part::Header {
            return Err(format!(
                "a line ahead of the header table that is neither empty nor its head `{HEAD}`"
            ));
        }
        if text.starts_with('#') {
            return self.heading(line);
        }
        match (self.part, indent) {
            (Part::Steps, 0) => self.item(line),
            (Part::Steps, _) => self.further(indent, text),
            (_, 0) => self.paragraph(line),
            _ => Err("an indented line outside a step's item".to_owned()),
        }
    }

    /// A table's first line is its head, its second its delimiter, and each line behind them a
    /// row of the head's count of cells. The first table is the header table.
    fn tabled(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        self.closed()?;
        let cells = cells(line)?;
        let Some(table) = &mut self.table else {
            let header = self.part == Part::Header;
            if !self.blank {
                return Err("a table with no empty line ahead of it".to_owned());
            }
            // The header table alone stands under its head, so a page shows one such table.
            match (header, line == HEAD) {
                (true, false) => return Err(format!("a header table whose head is no `{HEAD}`")),
                (false, true) => return Err(format!("a later table under the head `{HEAD}`")),
                _ => {}
            }
            cells.iter().try_for_each(|cell| whole(cell))?;
            let (cells, lines) = (cells.len(), 1);
            self.table = Some(Table {
                cells,
                lines,
                header,
            });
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
        match (table.header, &cells[..]) {
            (true, &[name, content]) => {
                plain(name, "a header row's name")?;
                if !self.rows.insert(name) {
                    return Err(format!("the header table's row `{name}` a second time"));
                }
                if name == REVISION || name == EFFECT {
                    plain(content, "a header row the reader reads")?;
                } else {
                    whole(content)?;
                }
                Ok(Line::Table(Some((name, content))))
            }
            _ => {
                cells.iter().try_for_each(|cell| whole(cell))?;
                Ok(Line::Table(None))
            }
        }
    }

    /// A line that opens with `#` behind line 1 is the heading of the next step.
    fn heading(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        self.closed()?;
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

    fn paragraph(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        match marker(line) {
            Marker::None => {}
            Marker::Refused(construct) => return Err(construct.to_owned()),
            Marker::Bullet(_) | Marker::Numbered(..) => return Err(MARGIN.to_owned()),
        }
        inline(line, &mut self.link)?;
        Ok(Line::Paragraph)
    }

    /// A line at a step's margin is an item line, `- **Label:** text`, whose label the step
    /// holds once. An Effect item is one line of capitals, digits, `-`, `,` and blanks.
    fn item(&mut self, line: &'a str) -> Result<Line<'a>, String> {
        self.closed()?;
        let named = |(label, text): &(&str, &str)| {
            let lettered = |byte: u8| byte.is_ascii_alphanumeric() || b" -".contains(&byte);
            let opened = label.starts_with(|first: char| first.is_ascii_alphabetic());
            opened && label.bytes().all(lettered) && !label.ends_with(' ') && !text.starts_with(' ')
        };
        let parts = line.strip_prefix("- **");
        let parts = parts.and_then(|rest| rest.split_once(":** "));
        let Some((label, text)) = parts.filter(named) else {
            return Err(match marker(line) {
                Marker::None => {
                    "a line at the margin of a step that is no item line `- \
                                 **Label:** text`"
                }
                Marker::Refused(construct) => construct,
                Marker::Bullet(_) | Marker::Numbered(..) => MARGIN,
            }
            .to_owned());
        };
        if !self.labels.insert(label) {
            return Err(format!("the label `{label}` a second time in its step"));
        }
        self.effect = label == EFFECT_ITEM;
        if !self.effect {
            inline(text, &mut self.link)?;
        } else if !text.bytes().all(|byte| {
            byte.is_ascii_uppercase() || byte.is_ascii_digit() || b"-, ".contains(&byte)
        }) {
            return Err(
                "an Effect item that holds other than capitals, digits, `-`, `,` and blanks"
                    .to_owned(),
            );
        }
        self.open.clear();
        self.open.push(Open {
            column: 2,
            number: None,
        });
        Ok(Line::Item(label, text))
    }

    /// A further line of an item stands at the column of an open item's text: 2 for the item
    /// line's, and the marker's column and width for a nested item's. A line of text goes on
    /// with the paragraph above it at the innermost column, or opens a paragraph behind an
    /// empty line at any open one, which closes the items right of it. A nested marker stands
    /// at an open column and opens an item of that column's item, and a numbered item counts
    /// on from the numbered item ahead of it in its list, or from 1.
    fn further(&mut self, indent: usize, text: &'a str) -> Result<Line<'a>, String> {
        let Some(innermost) = self.open.last().map(|open| open.column) else {
            return Err("a line of a step ahead of its first item".to_owned());
        };
        if self.effect {
            return Err("a further line of an Effect item, which is one line".to_owned());
        }
        let owner = self.open.iter().position(|open| open.column == indent);
        let (number, rest) = match marker(text) {
            Marker::None => {
                let owner = owner.filter(|_| self.blank || indent == innermost);
                let Some(owner) = owner else {
                    return Err(match self.blank {
                        true => format!(
                            "a line behind an empty line at an indent of {indent}, where no \
                             open item's text stands"
                        ),
                        false => format!(
                            "a further line at an indent of {indent}, where the text above \
                             it stands at {innermost}"
                        ),
                    });
                };
                self.open.truncate(owner + 1);
                inline(text, &mut self.link)?;
                return Ok(Line::Further(text));
            }
            Marker::Refused(construct) => return Err(construct.to_owned()),
            Marker::Bullet(rest) => (None, rest),
            Marker::Numbered(number, rest) => (Some(number), rest),
        };
        self.closed()?;
        let Some(owner) = owner else {
            return Err(format!(
                "a list marker at an indent of {indent}, where no open item's text stands"
            ));
        };
        let ahead = self.open.get(owner + 1).and_then(|open| open.number);
        let next = ahead.map_or(Some(1), |ahead| ahead.checked_add(1));
        if number.is_some() && number != next {
            return Err("a numbered item that does not count on from 1 in its list".to_owned());
        }
        if rest.starts_with('#') || !matches!(marker(rest), Marker::None) {
            return Err("a heading or a second list marker behind a list marker".to_owned());
        }
        self.open.truncate(owner + 1);
        self.open.push(Open {
            column: indent + text.len() - rest.len(),
            number,
        });
        inline(rest, &mut self.link)?;
        Ok(Line::Further(rest))
    }
}
