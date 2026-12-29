//! Cuts select a row's region from a document.
//!
//! The first cut takes the whole document text, and each later cut takes the preceding cut's result.
//! A heading, field, header row, line or decision row that a cut names must occur exactly once, a mark
//! that a cut uses must occur at least once, and each text result must be nonempty; otherwise the cut
//! fails with its name and its word. A `member` cut parses a text region as JSON, rejects duplicate
//! keys and refuses a region that holds a veiled character. An entries row's first cut walks the
//! `member` path from its element; on any other JSON value region, `flat` over a list of texts is the
//! one cut that applies.

use std::fmt;
use std::ops::Range;

use kestrike_tools::json::{self, Value};
use kestrike_tools::python;
use kestrike_tools::text::{self, Text};
use kestrike_tools::tools::activation_records::{field_span, step_span};

use super::markdown;
use super::texts::{joined, table_lines};

/// One step of a `member` path: a key of an object, an index of a list (negative from its end), the
/// one element of a list whose `id` is the text, or every element of a list with the rest of the path
/// applied to each.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Step {
    Key(String),
    Index(i64),
    Id(String),
    Every,
}

/// A cut of a row's region, read from its JSON form. `Step`, `Field`, `Section` and `Flat` join their
/// text's white-space runs into single blanks; the other text cuts keep the text unchanged. `Cells`
/// counts its cell from 0.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Cut {
    Step(String),
    Field { step: String, field: String },
    Section(String),
    Row(String),
    Line(String),
    Cells { id: String, cell: usize },
    Member(Vec<Step>),
    After(String),
    Before(String),
    AfterLast(String),
    Flat,
    Written,
}

/// The region a cut gives. A `member` cut refuses a reached JSON string that holds a lone surrogate,
/// returns any other reached string as `Text` and any non-string JSON value as `Value`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Region {
    Text(String),
    Value(Value),
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key(key) => write!(f, "{key:?}"),
            Self::Index(index) => write!(f, "{index}"),
            Self::Id(id) => write!(f, "{{\"id\": {id:?}}}"),
            Self::Every => f.write_str("\"*\""),
        }
    }
}

impl fmt::Display for Cut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Step(step) => write!(f, "cut step {step:?}"),
            Self::Field { step, field } => write!(f, "cut step {step:?} field {field:?}"),
            Self::Section(heading) => write!(f, "cut section {heading:?}"),
            Self::Row(row) => write!(f, "cut row {row:?}"),
            Self::Line(line) => write!(f, "cut line {line:?}"),
            Self::Cells { id, cell } => write!(f, "cut cells {id:?} cell {cell}"),
            Self::Member(path) => {
                let steps: Vec<String> = path.iter().map(ToString::to_string).collect();
                write!(f, "cut member [{}]", steps.join(", "))
            }
            Self::After(mark) => write!(f, "cut after {mark:?}"),
            Self::Before(mark) => write!(f, "cut before {mark:?}"),
            Self::AfterLast(mark) => write!(f, "cut after_last {mark:?}"),
            Self::Flat => f.write_str("cut flat"),
            Self::Written => f.write_str("cut written"),
        }
    }
}

/// The cause of a cut's failure: `Surrogate` where a text the cut reached holds a lone surrogate, and
/// `Other` for each further reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fault {
    Surrogate,
    Other,
}

/// A cut's failure: its cause and its line, `{cut}: {reason}` once the failing cut is named.
#[derive(Debug)]
pub(super) struct Failure {
    pub(super) fault: Fault,
    pub(super) line: String,
}

impl From<String> for Failure {
    fn from(line: String) -> Self {
        Self {
            fault: Fault::Other,
            line,
        }
    }
}

impl Failure {
    fn of(self, cut: &Cut) -> Self {
        Self {
            fault: self.fault,
            line: format!("{cut}: {}", self.line),
        }
    }
}

const MASKED: &str = "the region holds a literal's content, a link's destination or a fence's info \
                      string, which a member cut reads as no JSON";

const SPELLED: &str = "the region of a Markdown document holds a backslash, which a member cut reads \
                       as no JSON: a page shows an escape as the document spells it";

/// A text that a row's cuts and keys read, with its mask. The mask holds the text's bytes, with a
/// blank in place of each byte of a literal's content, of a link's destination or of a fence's
/// info string. The place of a mark holds where the mask holds a character other than white space
/// inside it, and at every place of a mark of white space alone. `page` is `true` for the text of
/// a Markdown document and for each part cut from it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Reading {
    text: String,
    mask: String,
    page: bool,
}

impl Reading {
    pub(super) fn plain(text: String) -> Self {
        Self {
            mask: text.clone(),
            text,
            page: false,
        }
    }

    pub(super) fn page(self) -> Self {
        Self { page: true, ..self }
    }

    /// `veiled` blanks in the mask each character of `text` that starts inside a range of `veils`
    /// and keeps each line feed. The ranges rise and none overlaps another.
    pub(super) fn veiled(text: String, veils: &[Range<usize>]) -> Self {
        let mut mask = String::with_capacity(text.len());
        let mut veils = veils.iter().peekable();
        for (at, each) in text.char_indices() {
            while veils.peek().is_some_and(|veil| veil.end <= at) {
                veils.next();
            }
            if each != '\n' && veils.peek().is_some_and(|veil| veil.start <= at) {
                mask.extend(std::iter::repeat_n(' ', each.len_utf8()));
            } else {
                mask.push(each);
            }
        }
        Self {
            text,
            mask,
            page: false,
        }
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn into_text(self) -> String {
        self.text
    }

    /// `json` requires `self.text == self.mask` because parsing discards character-mask
    /// information. A parse decodes each escape, and a page shows the escape's own characters, so
    /// `json` refuses a Markdown document's text that holds a backslash.
    pub(super) fn json(&self) -> Result<Value, String> {
        if self.text != self.mask {
            return Err(MASKED.to_owned());
        }
        if self.page && self.text.contains('\\') {
            return Err(SPELLED.to_owned());
        }
        json::parse_unique(&self.text).map_err(|error| format!("the document is no JSON: {error}"))
    }

    fn holds(&self, at: usize, mark: &str) -> bool {
        let inked = |text: &str| text.chars().any(|each| !text::is_space(u32::from(each)));
        !inked(mark) || inked(&self.mask[at..at + mark.len()])
    }

    /// The first place of `mark` at or behind `from` that holds.
    fn place(&self, mark: &str, mut from: usize) -> Option<usize> {
        loop {
            let at = from + self.text.get(from..)?.find(mark)?;
            if self.holds(at, mark) {
                return Some(at);
            }
            from = at + self.text[at..].chars().next()?.len_utf8();
        }
    }

    pub(super) fn find(&self, mark: &str) -> Option<usize> {
        self.place(mark, 0)
    }

    /// The last place of `mark` that holds.
    fn rfind(&self, mark: &str) -> Option<usize> {
        let mut last = None;
        let mut from = 0;
        while let Some(at) = self.place(mark, from) {
            last = Some(at);
            match self.text[at..].chars().next() {
                Some(first) => from = at + first.len_utf8(),
                None => break,
            }
        }
        last
    }

    /// The count of the places of `mark` that hold, left to right, none overlapping another.
    pub(crate) fn count(&self, mark: &str) -> usize {
        let (mut count, mut from) = (0, 0);
        while let Some(at) = self.place(mark, from) {
            count += 1;
            from = at + mark.len().max(1);
        }
        count
    }

    pub(super) fn starts_with(&self, mark: &str) -> bool {
        self.text.starts_with(mark) && self.holds(0, mark)
    }

    pub(super) fn ends_with(&self, mark: &str) -> bool {
        self.text.ends_with(mark) && self.holds(self.text.len() - mark.len(), mark)
    }

    pub(super) fn shown(&self) -> bool {
        self.holds(0, &self.text)
    }

    fn slice(&self, range: Range<usize>) -> Self {
        Self {
            text: self.text[range.clone()].to_owned(),
            mask: self.mask[range].to_owned(),
            page: self.page,
        }
    }

    /// A page removes the single backslash immediately preceding an escaped `|` before reading the
    /// table cell's text. The mask stays byte-aligned with the cell text.
    fn unpiped(&self) -> Self {
        let (mut text, mut mask, mut from) = (String::new(), String::new(), 0);
        for (at, _) in self.text.match_indices("\\|") {
            text.push_str(&self.text[from..at]);
            mask.push_str(&self.mask[from..at]);
            from = at + 1;
        }
        text.push_str(&self.text[from..]);
        mask.push_str(&self.mask[from..]);
        Self {
            text,
            mask,
            page: self.page,
        }
    }

    /// The text with each run of white space as one blank and none at either end, as `joined`
    /// gives it, and the mask's bytes of the characters kept.
    pub(super) fn joined(&self) -> Self {
        let (mut text, mut mask) = (String::new(), String::new());
        let mut gap = false;
        for (at, each) in self.text.char_indices() {
            if text::is_space(u32::from(each)) {
                gap = !text.is_empty();
                continue;
            }
            if gap {
                text.push(' ');
                mask.push(' ');
                gap = false;
            }
            text.push(each);
            mask.push_str(&self.mask[at..at + each.len_utf8()]);
        }
        Self {
            text,
            mask,
            page: self.page,
        }
    }
}

/// The region the row check carries from cut to cut: a text with its mask, or a JSON value.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Found {
    Text(Reading),
    Value(Value),
}

impl From<Found> for Region {
    fn from(found: Found) -> Self {
        match found {
            Found::Text(reading) => Self::Text(reading.into_text()),
            Found::Value(value) => Self::Value(value),
        }
    }
}

pub(super) fn cut_all(text: &str, cuts: &[Cut]) -> Result<Region, String> {
    cut_reading(&Reading::plain(text.to_owned()), cuts).map(Region::from)
}

/// `cut_reading` applies `cuts` in order to the whole of `reading`.
///
/// # Errors
///
/// `cut_reading` returns the first failure of a cut as `{cut}: {reason}`.
pub(super) fn cut_reading(reading: &Reading, cuts: &[Cut]) -> Result<Found, String> {
    let Some((first, rest)) = cuts.split_first() else {
        return Ok(Found::Text(reading.clone()));
    };
    cut_text(reading, first)
        .and_then(filled)
        .map_err(|failure| failure.of(first))
        .and_then(|found| cut_from(found, rest))
        .map_err(|failure| failure.line)
}

fn cut_from(mut region: Found, cuts: &[Cut]) -> Result<Found, Failure> {
    for each in cuts {
        region = apply(region, each).map_err(|failure| failure.of(each))?;
    }
    Ok(region)
}

/// `cut_element` applies `region` to `item`: the first cut, a `member` path, walks from `item`, and
/// each later cut takes the preceding cut's result.
///
/// # Errors
///
/// `cut_element` returns the first failure of a cut, whose line is `{cut}: {reason}`, and a refusal
/// where the first cut is no `member` cut.
pub(super) fn cut_element(item: &Value, region: &[Cut]) -> Result<Found, Failure> {
    let Some((first @ Cut::Member(path), rest)) = region.split_first() else {
        return Err("an entries row's region opens with a member cut"
            .to_owned()
            .into());
    };
    let found = walk(item, path)
        .map_err(Failure::from)
        .and_then(to_found)
        .and_then(filled)
        .map_err(|failure| failure.of(first))?;
    cut_from(found, rest)
}

fn apply(region: Found, each: &Cut) -> Result<Found, Failure> {
    let cut = match region {
        Found::Text(reading) => cut_text(&reading, each)?,
        Found::Value(Value::Array(items)) if matches!(each, Cut::Flat) => {
            let mut texts = Vec::with_capacity(items.len());
            for item in &items {
                match item {
                    Value::String(item) => texts.push(plain(item)?),
                    _ => return Err("the region is a list that holds no text".to_owned().into()),
                }
            }
            Found::Text(Reading::plain(joined(&texts.join(" "))))
        }
        Found::Value(_) => return Err("the region is no text".to_owned().into()),
    };
    filled(cut)
}

fn filled(region: Found) -> Result<Found, Failure> {
    match region {
        Found::Text(reading) if reading.text().is_empty() => {
            Err("the cut leaves an empty text".to_owned().into())
        }
        region => Ok(region),
    }
}

fn cut_text(reading: &Reading, each: &Cut) -> Result<Found, Failure> {
    let text = reading.text();
    Ok(Found::Text(match each {
        Cut::Member(path) => {
            return to_found(walk(&reading.json()?, path)?);
        }
        Cut::Flat => reading.joined(),
        Cut::Written => {
            return Err("the cut opens the region of a row over a `.rs` document"
                .to_owned()
                .into());
        }
        Cut::Step(step) => reading.slice(step_at(reading, step)?).joined(),
        Cut::Field { step, field } => {
            let step = reading.slice(step_at(reading, step)?);
            one_label(&step.mask, field)?;
            let span = field_span(&step.mask, field).map_err(|opened| opened.to_string())?;
            let end = item_end(&step.text()[span.clone()], &step.mask[span.clone()]);
            step.slice(span.start..span.start + end).joined()
        }
        Cut::Section(heading) => {
            let start = heading_line(reading, heading)?;
            reading
                .slice(start..next_line(reading, start + heading.len(), "## "))
                .joined()
        }
        Cut::Row(row) => {
            let lead = format!("| {row} |");
            let opened = lines_opening(reading, &lead);
            let [start] = opened[..] else {
                return Err(Failure::from(if opened.is_empty() {
                    "no line opens with it".to_owned()
                } else {
                    format!("{} lines open with it", opened.len())
                }));
            };
            let line = line_at(text, start);
            let mark = format!("{lead} ");
            if !line.starts_with(&mark) {
                return Err("its line has no blank behind the name's cell"
                    .to_owned()
                    .into());
            }
            if line.len() < mark.len() + 2 || !line.ends_with(" |") {
                return Err("its line has no closing \" |\"".to_owned().into());
            }
            reading.slice(start + mark.len()..start + line.len() - 2)
        }
        Cut::Line(mark) => {
            let start = opening(reading, mark)?;
            reading.slice(start..start + line_at(text, start).len())
        }
        Cut::Cells { id, cell } => {
            let lead = format!("| `{id}` |");
            let at = |line: &str| line.as_ptr().addr() - text.as_ptr().addr();
            let lines: Vec<&str> = table_lines(text)
                .into_iter()
                .filter(|(found, line)| found == id && reading.holds(at(line), &lead))
                .map(|(_, line)| line)
                .collect();
            let [line] = lines[..] else {
                return Err(format!("{} decision rows lead with it", lines.len()).into());
            };
            let row = text::strip_str(line);
            // `row` is a part of `text`, so the distance between their starts is its offset.
            let start = row.as_ptr().addr() - text.as_ptr().addr();
            let cells = markdown::cells(row);
            if cells.len() != 5 {
                return Err(
                    format!("its row holds {} cells, and five are asked", cells.len()).into(),
                );
            }
            let found = cells
                .get(*cell)
                .ok_or_else(|| format!("cell {cell} lies beyond the row's five cells"))?;
            let kept = text::strip_str(&row[found.clone()]);
            let start = start + kept.as_ptr().addr() - row.as_ptr().addr();
            let cell = reading.slice(start..start + kept.len());
            if reading.page { cell.unpiped() } else { cell }
        }
        Cut::After(mark) => reading.slice(found(reading.find(mark))? + mark.len()..text.len()),
        Cut::Before(mark) => reading.slice(0..found(reading.find(mark))?),
        Cut::AfterLast(mark) => reading.slice(found(reading.rfind(mark))? + mark.len()..text.len()),
    }))
}

fn found(at: Option<usize>) -> Result<usize, String> {
    at.ok_or_else(|| "the mark is absent".to_owned())
}

/// `reading.mask` preserves the text's byte offsets, and `Reading::slice` applies the range that
/// [`step_span`] returns to the text and to the mask.
fn step_at(reading: &Reading, step: &str) -> Result<Range<usize>, String> {
    let mask = &reading.mask;
    let span = step_span(mask, step).map_err(|opened| opened.to_string())?;
    let shown = |line: &str| line.chars().take(60).collect::<String>();
    let end = line_at(mask, span.end);
    if span.end < mask.len() && !(end.starts_with("## ") || end.starts_with("### ")) {
        return Err(format!(
            "it ends at the line {:?}, which opens no section and no step",
            shown(end)
        ));
    }
    match mask[span.clone()].split('\n').find(|line| stray(line)) {
        Some(line) => Err(format!(
            "its line {:?} opens a list item with no `- ` directly ahead of its text",
            shown(line)
        )),
        None => Ok(span),
    }
}

fn stray(line: &str) -> bool {
    let bytes = line.strip_prefix(' ').unwrap_or(line).as_bytes();
    let digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let marker = match bytes {
        [b'-' | b'*' | b'+', ..] => 1,
        _ if (1..=9).contains(&digits) && matches!(bytes.get(digits), Some(b'.' | b')')) => {
            digits + 1
        }
        _ => return false,
    };
    let plain = line.starts_with("- ") && !line[2..].starts_with([' ', '\t']);
    matches!(bytes.get(marker), Some(b' ' | b'\t')) && !plain
}

const FIELD_CONTENT: usize = 2;
const CODE_INDENT: usize = 4;

fn line_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1))
}

/// `item_end` returns the exclusive byte offset where the field's list-item text ends.
/// After a run of blank lines, indentation containing a tab or at least two spaces keeps the
/// next text line in the item. Any other indentation ends the item at the start of the run.
/// Immediately after a text line, a line indented by zero or one space ends the item if
/// [`markdown::interrupts`] identifies the line's position in `mask` as a block start.
fn item_end(item: &str, mask: &str) -> usize {
    let mut separator = None;
    let mut fence: Option<markdown::Fence> = None;
    let mut open = true;
    let mut contents = vec![FIELD_CONTENT];
    let mut coded = false;
    for start in line_starts(item).skip(1) {
        let line = line_at(item, start);
        let masked = line_at(mask, start);
        let text = line.trim_start_matches([' ', '\t']);
        let lead = &line[..line.len() - text.len()];
        let continues = lead.contains('\t') || lead.len() >= 2;
        if let Some(opened) = &fence {
            match markdown::closes(masked, opened) {
                Ok(true) => fence = None,
                Err(_) if !text.is_empty() && !continues => return start,
                Ok(false) | Err(_) => {}
            }
            continue;
        }
        if text.is_empty() {
            separator.get_or_insert(start);
            open = false;
            continue;
        }
        let parted = separator.take();
        match parted {
            Some(at) if !continues => return at,
            None if !continues && (!open || markdown::interrupts(masked)) => return start,
            _ => {}
        }
        if !continues {
            continue;
        }
        let column = columns(lead);
        let shown = masked.trim_start_matches([' ', '\t']);
        let marked = markdown::content(shown).filter(|_| !markdown::settles(shown));
        if parted.is_some() || marked.is_some() {
            while contents.len() > 1 && contents.last().is_some_and(|&content| column < content) {
                contents.pop();
            }
        }
        let innermost = contents.last().copied().unwrap_or(FIELD_CONTENT);
        coded = column >= innermost + CODE_INDENT && (parted.is_some() || coded);
        if coded {
            open = false;
            continue;
        }
        if let Some(rest) = marked {
            let behind = shown.len() - rest.len();
            let mark = shown[..behind].trim_end_matches([' ', '\t']).len();
            let pad = match behind - mark {
                blanks @ 1..=4 if !rest.is_empty() => blanks,
                _ => 1,
            };
            contents.push(column + mark + pad);
        }
        fence = markdown::opens(masked).ok().flatten();
        open = fence.is_none() && !markdown::settles(shown);
    }
    item.len()
}

fn columns(lead: &str) -> usize {
    lead.bytes().fold(0, |column, byte| match byte {
        b'\t' => (column / CODE_INDENT + 1) * CODE_INDENT,
        _ => column + 1,
    })
}

/// `one_label` holds where exactly one line of `step` opens with the bare label of `field`,
/// `- **{field}:**`, whatever follows the label on its line. [`field_span`] counts the lines that
/// open with the label and a blank, so a second item whose label ends its line is no second
/// opening to it: it ends the first item's span and stands on the page as an item of the same
/// name.
fn one_label(step: &str, field: &str) -> Result<(), String> {
    let label = format!("- **{field}:**");
    let labels = line_starts(step).filter(|&start| line_at(step, start).starts_with(&label));
    match labels.count() {
        1 => Ok(()),
        0 => Err("no line opens with it".to_owned()),
        count => Err(format!("{count} lines open with it")),
    }
}

/// `opening` is the start of the one line of `reading` that opens with `mark` at a place that
/// holds, where a line starts at the text's start and behind each line feed and ends ahead of the
/// next line feed.
fn opening(reading: &Reading, mark: &str) -> Result<usize, String> {
    let starts = lines_opening(reading, mark);
    match starts[..] {
        [start] => Ok(start),
        [] => Err("no line opens with it".to_owned()),
        _ => Err(format!("{} lines open with it", starts.len())),
    }
}

fn lines_opening(reading: &Reading, mark: &str) -> Vec<usize> {
    let text = reading.text();
    line_starts(text)
        .filter(|&start| line_at(text, start).starts_with(mark) && reading.holds(start, mark))
        .collect()
}

/// `heading_line` is the start of the one line of `reading` equal to `heading`, which a line feed
/// must follow.
fn heading_line(reading: &Reading, heading: &str) -> Result<usize, String> {
    let text = reading.text();
    let starts: Vec<usize> = line_starts(text)
        .filter(|&start| line_at(text, start) == heading && reading.holds(start, heading))
        .collect();
    match starts[..] {
        [start] if text[start + heading.len()..].starts_with('\n') => Ok(start),
        [_] | [] => Err("no line opens with it".to_owned()),
        _ => Err(format!("{} lines open with it", starts.len())),
    }
}

/// `next_line` returns the first line start after `from` where the line begins with `lead` at a
/// position `start` satisfying `reading.holds(start, lead)`, or `text.len()` if the search
/// reaches the end.
fn next_line(reading: &Reading, from: usize, lead: &str) -> usize {
    let text = reading.text();
    text[from..]
        .match_indices('\n')
        .map(|(at, _)| from + at + 1)
        .find(|&start| text[start..].starts_with(lead) && reading.holds(start, lead))
        .unwrap_or(text.len())
}

fn line_at(text: &str, start: usize) -> &str {
    text[start..].split('\n').next().unwrap_or_default()
}

fn plain(text: &Text) -> Result<String, Failure> {
    text.to_str().map(str::to_owned).ok_or_else(|| Failure {
        fault: Fault::Surrogate,
        line: format!("the text {} holds a lone surrogate", text.repr()),
    })
}

fn to_found(value: Value) -> Result<Found, Failure> {
    Ok(match value {
        Value::String(text) => Found::Text(Reading::plain(plain(&text)?)),
        value => Found::Value(value),
    })
}

fn walk(value: &Value, path: &[Step]) -> Result<Value, String> {
    let Some((step, rest)) = path.split_first() else {
        return Ok(value.clone());
    };
    match (step, value) {
        (Step::Key(key), Value::Object(object)) => match object.get(key) {
            Some(member) => walk(member, rest),
            None => Err(format!("the key {key:?} is absent")),
        },
        (Step::Index(index), Value::Array(items)) => {
            let at = if *index < 0 {
                i64::try_from(items.len())
                    .ok()
                    .and_then(|length| length.checked_add(*index))
            } else {
                Some(*index)
            };
            match at
                .and_then(|at| usize::try_from(at).ok())
                .and_then(|at| items.get(at))
            {
                Some(item) => walk(item, rest),
                None => Err(format!(
                    "the index {index} lies beyond a list of {}",
                    items.len()
                )),
            }
        }
        (Step::Id(id), Value::Array(items)) => {
            let named = Value::String(Text::from(id.as_str()));
            let matched: Vec<&Value> = items
                .iter()
                .filter(|item| match item {
                    Value::Object(object) => object
                        .get("id")
                        .is_some_and(|found| python::equal(found, &named)),
                    _ => false,
                })
                .collect();
            match matched[..] {
                [item] => walk(item, rest),
                _ => Err(format!("{} elements have the id {id:?}", matched.len())),
            }
        }
        (Step::Every, Value::Array(items)) => items
            .iter()
            .map(|item| walk(item, rest))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        (Step::Key(_), _) => Err(format!("the step {step} names a key of no object")),
        _ => Err(format!("the step {step} names an element of no list")),
    }
}
