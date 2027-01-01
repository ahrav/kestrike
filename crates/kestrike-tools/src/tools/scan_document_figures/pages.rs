//! [`page`] splits a document into sentences and table rows and records the active mark, if any, for each.

use std::sync::LazyLock;

use regex::Regex;

use super::wording::{bare, compiled, opens, plain, quantity, sized, tells};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

    fn read(line: &str) -> Option<Self> {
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
        held.then_some(kind)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub line: usize,
    /// Of a table's row, the sentence that introduces the table and the row of its heads. Empty for other text.
    pub under: String,
    pub text: String,
    pub reading: bool,
    pub mark: Option<Kind>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub parts: Vec<Part>,
    pub untaken: Vec<(usize, String)>,
}

static CASE: LazyLock<Regex> = LazyLock::new(|| compiled(r"^[a-z]\w*(?:::[a-z]\w*)+$"));

/// A comment that opens as a mark does. Of these comments [`Kind::read`] takes the marks, and [`page`]
/// lists every other one as untaken.
static DIRECTIVE: LazyLock<Regex> = LazyLock::new(|| {
    let kinds = Kind::ALL.map(Kind::word).join("|");
    compiled(&format!(r"(?i)^<!--\s*figures?(?:\s*:|\s+(?:{kinds})\b)"))
});

static ITEM: LazyLock<Regex> = LazyLock::new(|| compiled(r"^(?:[-*+]|\d{1,9}[.)])\s+"));

static HEADING: LazyLock<Regex> = LazyLock::new(|| compiled(r"^#{1,6}(?:\s|$)"));

static DELIMITER: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"^\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*)*\|?$"));

static ENDED: LazyLock<Regex> =
    LazyLock::new(|| compiled(r#"[.!?][*_)"'\]”’]*\s+(?P<next>[^\s\p{Ll}])"#));

#[derive(Default)]
struct Reader {
    page: Page,
    mark: Option<Kind>,
    prose: Vec<(usize, String)>,
    lead: String,
    under: String,
}

impl Reader {
    fn push(&mut self, line: usize, text: String, reading: bool) {
        self.page.parts.push(Part {
            line,
            under: self.under.clone(),
            text,
            reading,
            mark: self.mark,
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
            .map_or(String::new(), |(_, head)| format!("{lead}\n{head}"));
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
        self.under.clear();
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
    line.is_empty() || line.starts_with("<!--") || HEADING.is_match(line) || fence(line).is_some()
}

pub fn page(text: &str) -> Page {
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.trim_start_matches([' ', '\t', '>']).trim_end())
        .collect();
    let mut reader = Reader::default();
    let mut open: Option<(char, usize)> = None;
    let mut at = 0;
    while at < lines.len() {
        let (number, line) = (at + 1, lines[at]);
        let marked = at > 0 && DIRECTIVE.is_match(lines[at - 1]);
        at += 1;
        let next = lines.get(at).copied().unwrap_or("");
        if let Some((sign, length)) = open {
            if !line.is_empty() && line.trim_start_matches(sign).is_empty() && line.len() >= length
            {
                (open, reader.mark) = (None, None);
            } else if !line.is_empty() {
                reader.push(number, words(line), reports(line));
            }
        } else if line.is_empty() {
            reader.sentences();
            reader.mark = None;
        } else if DIRECTIVE.is_match(line) {
            let ahead = reader.prose.is_empty() && reader.mark.is_none() && !next.is_empty();
            reader.sentences();
            match Kind::read(line) {
                Some(kind) if ahead => reader.mark = Some(kind),
                _ => reader.page.untaken.push((number, words(line))),
            }
        } else if let Some(opened) = fence(line) {
            reader.sentences();
            reader.lead.clear();
            reader.mark = reader.mark.filter(|_| marked);
            open = Some(opened);
        } else if line.contains('|') && next.contains('|') && DELIMITER.is_match(next) {
            reader.sentences();
            let first = at - 1;
            while at < lines.len() && !ends_table(lines[at]) {
                at += 1;
            }
            let rows: Vec<(usize, String)> = (first..at)
                .map(|row| (row + 1, words(lines[row])))
                .collect();
            reader.table(&rows);
        } else {
            let item = ITEM.find(line).map_or(0, |found| found.end());
            let heading = HEADING.is_match(line);
            if item > 0 || heading {
                reader.sentences();
            }
            if heading {
                reader.mark = reader.mark.filter(|_| marked);
            }
            reader.prose.push((number, words(&line[item..])));
            if heading {
                reader.sentences();
                reader.mark = None;
            }
        }
    }
    reader.sentences();
    reader.page
}

#[cfg(test)]
#[path = "pages_tests.rs"]
mod tests;
