//! The reader of a runbook: its header rows, its steps and the one step it marks for two persons.
//!
//! A step runs from the one line that opens with `### Step N: ` to the next line that opens with
//! `#`, or to the text's end, and an item of a step runs from behind `- **Name:** ` at a line's
//! start to the next line that opens with `- **`, or to the step's end. [`step_span`] and
//! [`field_span`] cut those two, and [`read`] reads each step and item through them.
//!
//! The marked step is the one step whose Effect item holds [`MARK`] as a whole word between its
//! commas. The header row that [`EFFECT`] names repeats the word for the whole runbook and marks
//! no step: [`read`] holds it to the step the Effect items mark. Every number of a [`Runbook`] is
//! read from the text.
//!
//! [`read`] cuts raw lines and reads no Markdown beside them, so it refuses a text under which
//! the rendered page shows other words than the raw lines hold ([`unshown`]): a line, a mark or
//! a name that the page's reader never saw is no part of the runbook. The header rows are read
//! from the text's first table alone, the first run of lines that open with `|`, which stands
//! ahead of the first step.

use std::fmt;
use std::ops::Range;

use crate::readiness::EFFECT;
use crate::text::{is_space, lone_return};

/// The word an Effect item holds for the step that two persons decide.
pub const MARK: &str = "TWO-PERSON-REQUIRED";

/// The most steps of a runbook and the most backticked names of an Action item that [`read`]
/// takes: each step's items are cut from the whole text and each name is held to each other, so
/// the two bounds cap a reading at 256 cuts of the text and 256 comparisons a name.
const MOST: usize = 256;

/// The count of lines that open with a name where one line must: zero, or two and more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opened(usize);

impl fmt::Display for Opened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            0 => f.write_str("no line opens with it"),
            count => write!(f, "{count} lines open with it"),
        }
    }
}

/// One step's heading: its number and its title, the heading's text behind `### Step N: `
/// without white space at its end, by the crate's rule of white space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step<'a> {
    pub number: u64,
    pub title: &'a str,
}

/// What the checker reads of a runbook. `steps` holds every step in the text's order, numbered
/// from 1 with no gap. `slots` and `persons` are the backticked names of the marked step's Action
/// item in the order of their first places, each once: a name in braces is a role slot, held
/// without its braces, and every other name is a person. Each name is of visible ASCII
/// characters alone. The two lists hold one name or more between them, and no two of their
/// names are one handle, a letter's case set aside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runbook<'a> {
    pub revision: u64,
    pub steps: Vec<Step<'a>>,
    pub marked: u64,
    pub slots: Vec<&'a str>,
    pub persons: Vec<&'a str>,
}

impl<'a> Runbook<'a> {
    /// The steps ahead of the marked step, in order.
    pub fn ahead(&self) -> &[Step<'a>] {
        &self.steps[..self.steps.partition_point(|step| step.number < self.marked)]
    }
}

fn line_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1))
}

fn line_at(text: &str, start: usize) -> &str {
    text[start..].split('\n').next().unwrap_or_default()
}

/// `space` holds for white space by the crate's rule ([`is_space`]): Unicode's `White_Space` and
/// U+001C to U+001F. Every cut of this reader that sets white space aside does so by it.
fn space(code: char) -> bool {
    is_space(u32::from(code))
}

/// `opening` is the start of the one line of `text` that opens with `name`, where a line starts
/// at the text's start and behind each line feed.
fn opening(text: &str, name: &str) -> Result<usize, Opened> {
    let mut starts = line_starts(text).filter(|&start| line_at(text, start).starts_with(name));
    match (starts.next(), starts.count()) {
        (Some(start), 0) => Ok(start),
        (None, _) => Err(Opened(0)),
        (Some(_), more) => Err(Opened(more + 1)),
    }
}

/// `next_line` is the start of the first line behind `from` that opens with `lead`, or the length
/// of `text`.
fn next_line(text: &str, from: usize, lead: &str) -> usize {
    text[from..]
        .find(&format!("\n{lead}"))
        .map_or(text.len(), |at| from + at + 1)
}

/// `step_span` is the place of step `step` in `text`: from the line that opens with
/// `### Step {step}: ` to the next line that opens with `#`, or to the text's end. A line ends
/// at a line feed alone: a caller that holds a file's text reads its other line ends as line
/// feeds first ([`newlines`](crate::text::newlines)).
///
/// # Errors
///
/// `step_span` returns the count of lines that open with the heading where it is not one.
pub fn step_span(text: &str, step: &str) -> Result<Range<usize>, Opened> {
    let heading = format!("### Step {step}: ");
    let start = opening(text, &heading)?;
    Ok(start..next_line(text, start + heading.len(), "#"))
}

/// `field_span` is the place of the item `field` in the step text `step`: from behind
/// `- **{field}:** ` at a line's start to the next line that opens with `- **`, or to the step's
/// end. A line ends at a line feed alone, as for [`step_span`].
///
/// # Errors
///
/// `field_span` returns the count of lines that open with the item's name where it is not one.
pub fn field_span(step: &str, field: &str) -> Result<Range<usize>, Opened> {
    let name = format!("- **{field}:** ");
    let begin = opening(step, &name)? + name.len();
    Ok(begin..next_line(step, begin, "- **"))
}

/// `header` is the header table of `text`: the first run of lines that open with `|`, where it
/// stands ahead of the first step. A table of a step's body is none.
fn header(text: &str) -> &str {
    let step = |start: &usize| line_at(text, *start).starts_with("### Step ");
    let text = &text[..line_starts(text).find(step).unwrap_or(text.len())];
    let mut starts = line_starts(text);
    let table = |start: &usize| line_at(text, *start).starts_with('|');
    let Some(begin) = starts.by_ref().find(table) else {
        return "";
    };
    let end = starts.find(|start| !table(start)).unwrap_or(text.len());
    &text[begin..end]
}

/// `row` is the content of the row `name` of the header table `table`: the one line whose first
/// cell is `name`, however that cell is padded, read as `| {name} | Content |` with two cells
/// and returned without its two ends.
fn row<'a>(table: &'a str, name: &str) -> Result<&'a str, String> {
    let named = |line: &&str| {
        let cell = line.split('|').nth(1);
        cell.is_some_and(|cell| cell.trim_matches(space) == name)
    };
    let lines = line_starts(table).map(|start| line_at(table, start));
    let rows: Vec<&str> = lines.filter(named).collect();
    let [line] = rows[..] else {
        let count = Opened(rows.len());
        return Err(format!("the header row `{name}`: {count}"));
    };
    line.strip_prefix(&format!("| {name} | "))
        .and_then(|content| content.trim_end_matches(space).strip_suffix(" |"))
        .filter(|content| !content.contains('|'))
        .ok_or_else(|| format!("the header row `{name}` is no `| {name} | Content |`"))
}

/// `number` reads `digits` as a decimal number of ASCII digits alone.
fn number(digits: &str) -> Option<u64> {
    let plain = digits.bytes().all(|byte| byte.is_ascii_digit());
    plain.then(|| digits.parse().ok()).flatten()
}

/// `item` is the text of the item `field` of step `number`, each cut made by [`step_span`] and
/// [`field_span`]. The step holds one line that opens with the item's label: the cut takes the
/// label a blank follows, and a second item whose label ends its line stands on the page too.
fn item<'a>(text: &'a str, number: u64, field: &str) -> Result<&'a str, String> {
    let place = |opened| format!("the {field} item of step {number}: {opened}");
    let step = &text[step_span(text, &number.to_string()).map_err(place)?];
    let label = format!("- **{field}:**");
    let labels = line_starts(step).filter(|&start| line_at(step, start).starts_with(&label));
    match labels.count() {
        1 => Ok(&step[field_span(step, field).map_err(place)?]),
        count => Err(place(Opened(count))),
    }
}

/// `slot` is the name of the role slot `name` writes: the text inside its braces.
pub(super) fn slot(name: &str) -> Option<&str> {
    name.strip_prefix('{')?.strip_suffix('}')
}

/// `names` splits the backticked names of `action` into the role slots, each a name in braces
/// held without them, and the persons, every other name. Each name stands once, at its first
/// place. A name padded with one blank at each end is read without the two, as the rendered
/// page shows it. The item holds no link, no two backticks in a row and no brace beside a
/// backtick outside a name, and each line behind its first is indented.
fn names(action: &str) -> Result<(Vec<&str>, Vec<&str>), String> {
    let (mut slots, mut persons) = (Vec::new(), Vec::new());
    // A link's title is no text of the page: a name inside one would bind a person whom the
    // page's reader never saw. Two backticks in a row open a span of another width, whose
    // inner backticks cut no name, and a brace outside the backticks writes a role slot that
    // the cut would read as a person.
    let odd = ["](", "][", "``", "{`", "`}"];
    if let Some(mark) = odd.iter().find(|mark| action.contains(**mark)) {
        return Err(format!(
            "it holds {mark:?}, which writes a link, whose title the page does not show, a span \
             of two backticks or a brace outside the backticks"
        ));
    }
    // The item's further lines are indented. A line that opens at the margin is a bullet or a
    // paragraph of its own on the page, though the cut holds it.
    let margin = |line: &str| !line.is_empty() && !line.starts_with([' ', '\t']);
    if action.split('\n').skip(1).any(margin) {
        return Err("a line behind its first opens at the margin and is no part of it".to_owned());
    }
    let unclosed = || Err("a backtick opens no name that a second one closes".to_owned());
    // The pieces between backticks alternate: prose, a name, prose, and so on, ending in prose.
    // The backticks are counted ahead of any cut, so a text of them reserves nothing.
    let ticks = action.matches('`').count();
    if !ticks.is_multiple_of(2) {
        return unclosed();
    }
    if ticks / 2 > MOST {
        return Err(format!("it holds more than {MOST} backticked names"));
    }
    for name in action.split('`').skip(1).step_by(2) {
        let padded = name
            .strip_prefix(' ')
            .and_then(|name| name.strip_suffix(' '));
        let name = padded.unwrap_or(name);
        let (name, list) = match slot(name) {
            Some(slot) => (slot, &mut slots),
            None => (name, &mut persons),
        };
        // White space, a format character or a letter of another script could write one
        // handle in two spellings that the page shows alike, so a name is of visible ASCII
        // characters alone.
        let visible = name.bytes().all(|byte| byte.is_ascii_graphic());
        if name.is_empty() || !visible || name.contains(['{', '}']) {
            return Err(format!(
                "the name `{name}` is empty, holds a character that is no visible ASCII one or \
                 holds a brace that is no role slot's pair"
            ));
        }
        if !list.contains(&name) {
            list.push(name);
        }
    }
    if slots.is_empty() && persons.is_empty() {
        return Err("it names no role slot and no person".to_owned());
    }
    // One handle in two spellings is one person, and a name is a role slot or a person. The
    // names are ASCII, so a letter's case is the one difference two spellings of a handle have.
    let all: Vec<&str> = slots.iter().chain(&persons).copied().collect();
    for (index, name) in all.iter().enumerate() {
        let same = |other: &&&str| name.eq_ignore_ascii_case(other);
        if let Some(other) = all[index + 1..].iter().find(same) {
            return Err(format!(
                "the names `{name}` and `{other}` are one handle, in braces and outside them or \
                 in two spellings"
            ));
        }
    }
    Ok((slots, persons))
}

/// `marks` is whether the Effect item `effect` holds [`MARK`] as a whole word between its commas
/// and line ends, or `None` where it holds the word inside a longer one.
fn marks(effect: &str) -> Option<bool> {
    let words = effect.split([',', '\n']);
    let whole = words
        .filter(|word| word.trim_matches(space) == MARK)
        .count();
    (whole == effect.matches(MARK).count()).then_some(whole > 0)
}

/// `stated` is the step number the row `effect` of the header states behind its one [`MARK`]:
/// the decimal number of ` (step N` that a `,` or a `)` closes. The word stands whole, at the
/// row's start or behind a comma.
fn stated(effect: &str) -> Option<u64> {
    let mut places = effect.match_indices(MARK);
    let (Some((at, _)), None) = (places.next(), places.next()) else {
        return None;
    };
    // The word stands whole: at the row's start or behind a comma.
    let ahead = effect[..at].trim_end_matches(space);
    if !(ahead.is_empty() || ahead.ends_with(',')) {
        return None;
    }
    let behind = effect[at + MARK.len()..].strip_prefix(" (step ")?;
    let end = behind.find(|code: char| !code.is_ascii_digit())?;
    behind[end..]
        .starts_with([',', ')'])
        .then(|| number(&behind[..end]))
        .flatten()
}

/// `unshown` names a construct of `text` under which the rendered page shows other words than
/// the raw lines hold, so that a cut of raw lines could read a line, a mark or a name that the
/// page's reader never saw: a comment; a `<` that opens a tag of raw HTML or an autolink, whose
/// own text the page does not show; three backticks or tildes in a row, which fence a block
/// wherever they stand in a line; an image, whose description is no text of the page; a `]`
/// with a `:` behind it, which closes the label of a link reference definition wherever the
/// label opens, at a line's start, behind a quote's or a list's marker or on a line ahead; a
/// backslash ahead of a backtick, which opens no name on the page; a line that opens with `#`
/// and is no heading, which the page shows as text while the cuts end a step at it; and a
/// carriage return with no line feed behind it, which ends a line on the page and none for the
/// cuts.
fn unshown(text: &str) -> Option<&'static str> {
    let tag = |(at, _): (usize, &str)| {
        let opens = |next: char| next.is_ascii_alphabetic() || "/!?".contains(next);
        text[at + 1..].starts_with(opens)
    };
    // A heading is one to six `#` with a blank, a tab or the line's end behind them.
    let hashed = |start: usize| {
        let line = line_at(text, start).trim_end_matches('\r');
        let behind = line.trim_start_matches('#');
        let marks = line.len() - behind.len();
        marks > 6 || marks > 0 && !(behind.is_empty() || behind.starts_with([' ', '\t']))
    };
    if text.contains("<!--") {
        Some("`<!--`, and a comment hides lines from the page's reader")
    } else if text.match_indices('<').any(tag) {
        Some("a `<` that opens raw HTML or an autolink, whose own text the page does not show")
    } else if text.contains("```") || text.contains("~~~") {
        Some("three backticks or tildes in a row, which fence a block the cuts would read as live")
    } else if text.contains("![") {
        Some("an image, whose description the page does not show")
    } else if text.contains("]:") {
        Some("`]:`, which closes the label of a link reference definition, no text of the page")
    } else if text.contains("\\`") {
        Some("a backslash ahead of a backtick, which opens no name on the page")
    } else if line_starts(text).any(hashed) {
        Some("a line that opens with `#` and is no heading, at which the cuts would end a step")
    } else if lone_return(text).is_some() {
        Some("a carriage return with no line feed behind it, which ends no line for the cuts")
    } else {
        None
    }
}

/// `read` reads the header rows, the steps and the marked step of the runbook `text`, whose lines
/// end with line feeds, a carriage return ahead of one or none: the tool reads a commit's text
/// with every line end as a line feed first, and `read` takes no text with a carriage return
/// that no line feed follows.
///
/// # Errors
///
/// `read` returns one sentence where the text gives no single reading: a text that holds a
/// construct [`unshown`] names, more than [`MOST`] steps or names of the Action item, a
/// header row `Revision` or [`EFFECT`] that stands no single time in the first table, which
/// stands ahead of the first step, or is no `| Name | Content |` of two cells, a revision that
/// is no number, a line that opens with `### Step ` and is no `### Step N: Title` with N one
/// above the step before it and a title of more than white space, a step with no single Effect
/// item or with one that holds [`MARK`] inside a longer word, no marked step or more than one,
/// a header row [`EFFECT`] that does not hold [`MARK`]
/// once, whole, with ` (step N,` or ` (step N)` behind it for the marked step's number, and a
/// marked step with no single Action item, with a link in that item or a line behind its first
/// that opens at the margin, with a backtick that opens no name, with a name that is empty,
/// holds a character that is no visible ASCII one or holds a brace beside a role slot's pair,
/// with no name at all, or with two names that are one handle. White space is read by the
/// crate's rule ([`space`]).
pub fn read(text: &str) -> Result<Runbook<'_>, String> {
    if let Some(construct) = unshown(text) {
        return Err(format!("it holds {construct}"));
    }
    let table = header(text);
    let revision = row(table, "Revision")?;
    let revision = number(revision)
        .ok_or_else(|| format!("the header row `Revision` reads `{revision}`, no number"))?;
    let mut steps: Vec<Step<'_>> = Vec::new();
    for line in line_starts(text).map(|start| line_at(text, start)) {
        let Some(heading) = line.strip_prefix("### Step ") else {
            continue;
        };
        let number = u64::try_from(steps.len() + 1).unwrap_or(u64::MAX);
        if steps.len() == MOST {
            return Err(format!("it holds more than {MOST} steps"));
        }
        let titled = |title: &str| !title.trim_matches(space).is_empty();
        match heading.split_once(": ") {
            Some((digits, title)) if digits == number.to_string() && titled(title) => {
                let title = title.trim_end_matches(space);
                steps.push(Step { number, title });
            }
            _ => {
                return Err(format!(
                    "the heading `{line}` is no `### Step N: Title` with N counted from 1 with no gap"
                ));
            }
        }
    }
    let mut marked = Vec::new();
    for step in &steps {
        let number = step.number;
        match marks(item(text, number, "Effect")?) {
            Some(true) => marked.push(number),
            Some(false) => {}
            None => {
                return Err(format!(
                    "the Effect item of step {number} holds {MARK} inside a longer word"
                ));
            }
        }
    }
    let [marked] = marked[..] else {
        return Err(format!(
            "the steps whose Effect item holds {MARK} are {marked:?}, and one step is marked"
        ));
    };
    if stated(row(table, EFFECT)?) != Some(marked) {
        return Err(format!(
            "the header row `{EFFECT}` does not read `{MARK} (step {marked}` once, closed by a \
             comma or a bracket, and step {marked}'s Effect item holds the word"
        ));
    }
    let (slots, persons) = names(item(text, marked, "Action")?)
        .map_err(|reason| format!("the Action item of step {marked}: {reason}"))?;
    Ok(Runbook {
        revision,
        steps,
        marked,
        slots,
        persons,
    })
}

#[cfg(test)]
#[path = "runbook_tests.rs"]
mod tests;
