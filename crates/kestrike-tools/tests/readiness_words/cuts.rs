//! Cuts select a row's region from a document.
//!
//! The first cut takes the whole document text, and each later cut takes the preceding cut's result.
//! A heading, field, header row, line or decision row that a cut names must occur exactly once, a mark
//! that a cut uses must occur at least once, and each text result must be nonempty; otherwise the cut
//! fails with its name and its word. A `member` cut parses a text region as JSON and rejects duplicate
//! keys. An entries row's first cut walks the `member` path from its element; on any other JSON value
//! region, `flat` over a list of texts is the one cut that applies.

use std::fmt;

use kestrike_tools::json::{self, Value};
use kestrike_tools::python;
use kestrike_tools::text::{self, Text};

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

pub(super) fn cut_all(text: &str, cuts: &[Cut]) -> Result<Region, String> {
    cut_from(Region::Text(text.to_owned()), cuts).map_err(|failure| failure.line)
}

fn cut_from(mut region: Region, cuts: &[Cut]) -> Result<Region, Failure> {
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
pub(super) fn cut_element(item: &Value, region: &[Cut]) -> Result<Region, Failure> {
    let Some((first @ Cut::Member(path), rest)) = region.split_first() else {
        return Err("an entries row's region opens with a member cut"
            .to_owned()
            .into());
    };
    let found = walk(item, path)
        .map_err(Failure::from)
        .and_then(to_region)
        .and_then(filled)
        .map_err(|failure| failure.of(first))?;
    cut_from(found, rest)
}

fn apply(region: Region, each: &Cut) -> Result<Region, Failure> {
    let cut = match region {
        Region::Text(text) => cut_text(&text, each)?,
        Region::Value(Value::Array(items)) if matches!(each, Cut::Flat) => {
            let mut texts = Vec::with_capacity(items.len());
            for item in &items {
                match item {
                    Value::String(item) => texts.push(plain(item)?),
                    _ => return Err("the region is a list that holds no text".to_owned().into()),
                }
            }
            Region::Text(joined(&texts.join(" ")))
        }
        Region::Value(_) => return Err("the region is no text".to_owned().into()),
    };
    filled(cut)
}

fn filled(region: Region) -> Result<Region, Failure> {
    match region {
        Region::Text(text) if text.is_empty() => {
            Err("the cut leaves an empty text".to_owned().into())
        }
        region => Ok(region),
    }
}

fn cut_text(text: &str, each: &Cut) -> Result<Region, Failure> {
    Ok(Region::Text(match each {
        Cut::Member(path) => {
            let value = json::parse_unique(text)
                .map_err(|error| format!("the document is no JSON: {error}"))?;
            return to_region(walk(&value, path)?);
        }
        Cut::Flat => joined(text),
        Cut::Step(step) => {
            let (start, end) = step_at(text, step)?;
            joined(&text[start..end])
        }
        Cut::Field { step, field } => {
            let (start, end) = step_at(text, step)?;
            let step = &text[start..end];
            let mark = format!("- **{field}:** ");
            let begin = opening(step, &mark)? + mark.len();
            joined(&step[begin..next_line(step, begin, "- **")])
        }
        Cut::Section(heading) => {
            let start = heading_line(text, heading)?;
            joined(&text[start..next_line(text, start + heading.len(), "## ")])
        }
        Cut::Row(row) => {
            let lead = format!("| {row} |");
            let opened = lines_opening(text, &lead);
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
            line[mark.len()..line.len() - 2].to_owned()
        }
        Cut::Line(mark) => line_at(text, opening(text, mark)?).to_owned(),
        Cut::Cells { id, cell } => {
            let lines: Vec<&str> = table_lines(text)
                .into_iter()
                .filter(|(found, _)| found == id)
                .map(|(_, line)| line)
                .collect();
            let [line] = lines[..] else {
                return Err(format!("{} decision rows lead with it", lines.len()).into());
            };
            let cells: Vec<&str> = text::strip_str(line)
                .trim_matches('|')
                .split('|')
                .map(text::strip_str)
                .collect();
            if cells.len() != 5 {
                return Err(
                    format!("its row holds {} cells, and five are asked", cells.len()).into(),
                );
            }
            cells
                .get(*cell)
                .ok_or_else(|| format!("cell {cell} lies beyond the row's five cells"))?
                .to_string()
        }
        Cut::After(mark) => text[found(text.find(mark.as_str()))? + mark.len()..].to_owned(),
        Cut::Before(mark) => text[..found(text.find(mark.as_str()))?].to_owned(),
        Cut::AfterLast(mark) => text[found(text.rfind(mark.as_str()))? + mark.len()..].to_owned(),
    }))
}

fn found(at: Option<usize>) -> Result<usize, String> {
    at.ok_or_else(|| "the mark is absent".to_owned())
}

fn step_at(text: &str, step: &str) -> Result<(usize, usize), String> {
    let mark = format!("### Step {step}: ");
    let start = opening(text, &mark)?;
    Ok((start, next_line(text, start + mark.len(), "#")))
}

fn line_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1))
}

/// `opening` is the start of the one line of `text` that opens with `mark`, where a line starts at the
/// text's start and behind each line feed and ends ahead of the next line feed.
fn opening(text: &str, mark: &str) -> Result<usize, String> {
    let starts = lines_opening(text, mark);
    match starts[..] {
        [start] => Ok(start),
        [] => Err("no line opens with it".to_owned()),
        _ => Err(format!("{} lines open with it", starts.len())),
    }
}

fn lines_opening(text: &str, mark: &str) -> Vec<usize> {
    line_starts(text)
        .filter(|&start| line_at(text, start).starts_with(mark))
        .collect()
}

/// `heading_line` is the start of the one line of `text` equal to `heading`, which a line feed must
/// follow.
fn heading_line(text: &str, heading: &str) -> Result<usize, String> {
    let starts: Vec<usize> = line_starts(text)
        .filter(|&start| line_at(text, start) == heading)
        .collect();
    match starts[..] {
        [start] if text[start + heading.len()..].starts_with('\n') => Ok(start),
        [_] | [] => Err("no line opens with it".to_owned()),
        _ => Err(format!("{} lines open with it", starts.len())),
    }
}

fn next_line(text: &str, from: usize, lead: &str) -> usize {
    text[from..]
        .find(&format!("\n{lead}"))
        .map_or(text.len(), |at| from + at + 1)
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

fn to_region(value: Value) -> Result<Region, Failure> {
    Ok(match value {
        Value::String(text) => Region::Text(plain(&text)?),
        value => Region::Value(value),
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
