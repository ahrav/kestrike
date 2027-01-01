//! [`page`] splits a document into sentences and table rows and records the active mark, if any, for each.

use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;

use super::wording::{bare, comments, compiled, opens, plain, quantity, sized, tells};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Bound,
    Input,
    ToolTime,
    FaultOutcome,
    Simulated,
}

impl Kind {
    pub const ALL: [Self; 5] = [
        Self::Bound,
        Self::Input,
        Self::ToolTime,
        Self::FaultOutcome,
        Self::Simulated,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Self::Bound => "bound",
            Self::Input => "input",
            Self::ToolTime => "tool-time",
            Self::FaultOutcome => "fault-outcome",
            Self::Simulated => "simulated",
        }
    }

    pub fn mark(self) -> String {
        let case = if self == Self::Simulated {
            " MODULE::CASE"
        } else {
            ""
        };
        format!("<!-- figures: {}{case} -->", self.word())
    }

    /// `read` returns the kind of the mark `line` and the case that a mark of a simulated figure names.
    fn read(line: &str) -> Option<Mark> {
        let mark = line.strip_prefix("<!-- figures: ")?.strip_suffix(" -->")?;
        let (word, case) = mark
            .split_once(' ')
            .map_or((mark, None), |(word, case)| (word, Some(case)));
        let kind = Self::ALL.into_iter().find(|kind| kind.word() == word)?;
        let held = match (kind, case) {
            (Self::Simulated, Some(case)) => CASE.is_match(case),
            (Self::Simulated, None) => false,
            (_, case) => case.is_none(),
        };
        held.then(|| (kind, case.unwrap_or_default().into()))
    }
}

pub type Mark = (Kind, Rc<str>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub line: usize,
    /// Of a table's row, the sentence that introduces the table and the row of its heads, which the rows of the
    /// table share. Empty for other text.
    pub under: Rc<str>,
    pub text: String,
    pub reading: bool,
    pub mark: Option<Mark>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub parts: Vec<Part>,
    /// Each mark that [`covers`] refuses.
    pub untaken: Vec<(usize, String)>,
    /// The opening line of each fenced block that has no closing line at its own column or right of it, or
    /// that opens behind the sign of a list item, where the scan follows none.
    pub unclosed: Vec<(usize, String)>,
    /// The number of each line whose mark the page takes.
    pub taken: Vec<usize>,
}

static CASE: LazyLock<Regex> = LazyLock::new(|| compiled(r"^[a-z]\w*(?:::[a-z]\w*)+$"));

/// A comment that opens as a mark does. Of these comments [`covers`] takes the marks, and [`page`] lists
/// every other one as untaken.
static DIRECTIVE: LazyLock<Regex> = LazyLock::new(|| {
    let kinds = Kind::ALL.map(Kind::word).join("|");
    compiled(&format!(r"(?i)^<!--\s*figures?(?:\s*:|\s+(?:{kinds})\b)"))
});

/// The signs of a list item, with those of an item or a quote that opens on the same line.
static ITEM: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"^(?:(?:[-*+]|\d{1,9}[.)])\s+(?:>\s?)*)+"));

static HEADING: LazyLock<Regex> = LazyLock::new(|| compiled(r"^#{1,6}(?:\s|$)"));

/// The line under an underlined heading, or a rule.
static UNDERLINE: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"^(?:=+|-+|(?:\*\s*){3,}|(?:-\s*){3,}|(?:_\s*){3,})$"));

static DELIMITER: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"^\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*)*\|?$"));

static ENDED: LazyLock<Regex> =
    LazyLock::new(|| compiled(r#"[.!?][*_)"'\]”’]*\s+(?P<next>[^\s\p{Ll}])"#));

#[derive(Default)]
struct Reader {
    page: Page,
    mark: Option<Mark>,
    prose: Vec<(usize, String)>,
    lead: String,
    under: Rc<str>,
}

impl Reader {
    fn push(&mut self, line: usize, text: String, reading: bool) {
        self.page.parts.push(Part {
            line,
            under: Rc::clone(&self.under),
            text,
            reading,
            mark: self.mark.clone(),
        });
    }

    fn sentences(&mut self) {
        let mut text = String::new();
        let mut starts = Vec::new();
        for (line, words) in std::mem::take(&mut self.prose) {
            if !text.is_empty() {
                text.push(' ');
            }
            starts.push((text.len(), line));
            text.push_str(&words);
        }
        let Some(&(_, mut line)) = starts.first() else {
            return;
        };
        let read = bare(&text);
        let mut from = 0;
        for end in ends(&read) {
            if let Some((_, at)) = starts.iter().rev().find(|(start, _)| *start <= from) {
                line = *at;
            }
            let sentence = &read[from..end];
            let reading = reports(sentence);
            self.push(line, text[from..end].trim_end().to_owned(), reading);
            sentence.clone_into(&mut self.lead);
            from = end;
        }
    }

    fn table(&mut self, rows: &[(usize, String)]) {
        let lead = std::mem::take(&mut self.lead);
        let introduced = tells(&plain(&lead));
        self.under = rows
            .first()
            .map_or_else(Rc::default, |(_, head)| format!("{lead}\n{head}").into());
        let mut heads: Vec<bool> = Vec::new();
        for (at, (line, row)) in rows.iter().enumerate() {
            if at == 1 {
                continue;
            }
            let cells: Vec<String> = cells(row).into_iter().map(bare).collect();
            let reading = cells.iter().enumerate().any(|(column, cell)| {
                let headed = heads.get(column).copied().unwrap_or(false);
                let mut from = 0;
                let told = ends(cell).into_iter().any(|end| {
                    let sentence = &cell[from..end];
                    from = end;
                    reports(sentence)
                });
                let cell = plain(cell);
                told || at > 0 && (introduced || headed) && (quantity(&cell) || opens(&cell))
            });
            if at == 0 {
                heads = cells
                    .iter()
                    .map(|cell| plain(cell))
                    .map(|cell| tells(&cell) && !sized(&cell))
                    .collect();
            }
            self.push(*line, row.clone(), reading);
        }
        self.under = Rc::default();
    }
}

fn reports(bare: &str) -> bool {
    let read = plain(bare);
    quantity(&read) && tells(&read)
}

fn ends(bare: &str) -> Vec<usize> {
    ENDED
        .captures_iter(bare)
        .filter(|found| {
            let before = &bare[..found.get_match().start()];
            !before.ends_with("e.g") && !before.ends_with("i.e")
        })
        .map(|found| found.name("next").map_or(bare.len(), |next| next.start()))
        .chain([bare.len()])
        .collect()
}

/// `cells` splits a table row at each `|` that no backslash escapes, also inside a code span. One such
/// `|` at each end of the row bounds the row and no cell.
fn cells(row: &str) -> Vec<&str> {
    let mut cells = Vec::new();
    let (mut from, mut escaped) = (0, false);
    for (at, sign) in row.char_indices() {
        if sign == '|' && !escaped {
            if at > 0 {
                cells.push(&row[from..at]);
            }
            from = at + 1;
        }
        escaped = sign == '\\' && !escaped;
    }
    if from < row.len() {
        cells.push(&row[from..]);
    }
    cells
}

fn words(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn fence(line: &str) -> Option<(char, usize)> {
    let sign = line.chars().next().filter(|sign| "`~".contains(*sign))?;
    let rest = line.trim_start_matches(sign);
    let length = line.len() - rest.len();
    (length >= 3 && !(sign == '`' && rest.contains(sign))).then_some((sign, length))
}

fn ends_table(line: &str) -> bool {
    line.is_empty()
        || line.starts_with("<!--")
        || HEADING.is_match(line)
        || UNDERLINE.is_match(line)
        || fence(line).is_some()
}

/// `placed` takes up to `most` quote signs off `line`, each with one space behind it, and returns their count,
/// the column of the rest and its text.
fn placed(line: &str, most: usize) -> (usize, usize, &str) {
    let (mut rest, mut depth) = (line, 0);
    while depth < most
        && let Some(inner) = rest.trim_start().strip_prefix('>')
    {
        rest = inner.strip_prefix(' ').unwrap_or(inner);
        depth += 1;
    }
    let text = rest.trim_start();
    let ahead = rest[..rest.len() - text.len()].chars();
    let column = ahead.map(|sign| if sign == '\t' { 4 } else { 1 }).sum();
    (depth, column, text.trim_end())
}

/// Whether `line` holds the signs that close the fenced block that `opener` opens.
fn closes(opener: &str, line: &str) -> bool {
    fence(opener).is_some_and(|(sign, length)| {
        line.len() >= length && line.trim_start_matches(sign).is_empty()
    })
}

/// `covers` returns the mark in `lines[at]` and the end of the block that it covers. The mark stands
/// alone on its line, with a blank line or the page's start above it, at most three columns in, outside a quote.
/// The block directly below it stands at its column: the lines up to the next blank line, or a fenced block up to
/// its closing line. For a mark that stands otherwise, and for a block in which another one begins, `covers`
/// returns none.
fn covers(lines: &[&str], at: usize) -> Option<(Mark, usize)> {
    let stands = |at: usize| placed(lines[at], 0);
    let ((_, column, line), first) = (stands(at), at + 1);
    let mark = Kind::read(line)?;
    let opener = lines.get(first)?.trim();
    let fenced = fence(opener).is_some();
    let end = if fenced {
        1 + (first + 1..lines.len()).find(|&at| closes(opener, stands(at).2))?
    } else {
        let blank = (first..lines.len()).find(|&at| stands(at).2.is_empty());
        blank.unwrap_or(lines.len())
    };
    let begins = |text: &str| text.starts_with('>') || ITEM.is_match(text) || ends_table(text);
    let held = |at: usize| {
        let (_, stood, text) = stands(at);
        fenced && text.is_empty() || stood >= column && (fenced || !begins(text))
    };
    let apart = at == 0 || stands(at - 1).2.is_empty();
    let level = stands(first).1 == column && (!fenced || stands(end - 1).1 == column);
    let whole = first < end && level && (first..end).all(held);
    (apart && column <= 3 && whole).then_some((mark, end))
}

/// `marks` returns the index of each line of `text` whose mark [`page`] takes.
pub fn marks(text: &str) -> Vec<usize> {
    if !text.contains("<!-- figures: ") {
        return Vec::new();
    }
    let taken = page(text).taken.into_iter();
    taken.map(|number| number - 1).collect()
}

pub fn page(text: &str) -> Page {
    let lines: Vec<&str> = text.lines().collect();
    let mut reader = Reader::default();
    let mut open: Option<usize> = None;
    let (mut at, mut until, mut before) = (0, 0, 0);
    while at < lines.len() {
        if at == until {
            reader.sentences();
            reader.mark = None;
        }
        let block = open.map(|opener| (opener, placed(lines[opener], usize::MAX)));
        let most = block.map_or(usize::MAX, |(_, (quoted, ..))| quoted);
        let (depth, column, line) = placed(lines[at], most);
        if let Some((number, (quoted, least, opener))) = block {
            let left = depth < quoted || !line.is_empty() && column < least;
            let closed = depth == quoted && closes(opener, line) && column < least + 4;
            if left || closed {
                // The signs can close this block or open another behind the end of its list item.
                if left && closed {
                    reader.page.unclosed.push((number + 1, words(opener)));
                }
                open = None;
                at += usize::from(closed);
                continue;
            }
        }
        at += 1;
        let number = at;
        if DIRECTIVE.is_match(line) || comments(line).any(|comment| DIRECTIVE.is_match(comment)) {
            match covers(&lines, at - 1).filter(|_| open.is_none()) {
                Some((mark, end)) => {
                    (reader.mark, until) = (Some(mark), end);
                    reader.page.taken.push(number);
                }
                None => reader.page.untaken.push((number, words(line))),
            }
        }
        if depth > before {
            reader.sentences();
        }
        before = depth;
        let row = |at: usize| {
            let row = lines.get(at).map(|line| placed(line, usize::MAX));
            row.filter(|row| row.0 == depth).map_or("", |row| row.2)
        };
        if open.is_some() {
            if !line.is_empty() {
                reader.push(number, words(line), reports(line));
            }
        } else if line.is_empty() || DIRECTIVE.is_match(line) || UNDERLINE.is_match(line) {
            reader.sentences();
        } else if fence(line).is_some() {
            reader.sentences();
            reader.lead.clear();
            open = Some(at - 1);
        } else if line.contains('|') && row(at).contains('|') && DELIMITER.is_match(row(at)) {
            reader.sentences();
            let mut rows = vec![(number, words(line))];
            while !ends_table(row(at)) {
                rows.push((at + 1, words(row(at))));
                at += 1;
            }
            reader.table(&rows);
        } else {
            let item = ITEM.find(line).map_or(0, |found| found.end());
            let heading = HEADING.is_match(line);
            if item > 0 || heading {
                reader.sentences();
            }
            if item > 0 && fence(&line[item..]).is_some() {
                reader.page.unclosed.push((number, words(line)));
            }
            reader.prose.push((number, words(&line[item..])));
            if heading {
                reader.sentences();
            }
        }
    }
    reader.sentences();
    let open = open.map(|opener| (opener + 1, words(lines[opener])));
    reader.page.unclosed.extend(open);
    reader.page
}

#[cfg(test)]
#[path = "pages_tests.rs"]
mod tests;
