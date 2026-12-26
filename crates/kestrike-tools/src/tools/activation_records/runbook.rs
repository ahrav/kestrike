//! The reader of a runbook: its header rows, its steps and the one step it marks for two persons.
//!
//! [`read`] takes a runbook in one strict form alone. It splits the text into lines ([`lines`]),
//! has a [`Pass`] give every line one class and hold it to the form, over the whole text and
//! ahead of any reading, and builds its reading from the classified lines with no further cut
//! of the raw text. A text outside the form is refused by `line N: ` and the construct. The form
//! is narrower than Markdown so that, for a text the reader takes, the page that a renderer of
//! CommonMark with GitHub's tables makes and the raw lines agree on the step headings, on each
//! step's items and on the header table's rows: the reader reads as a step's text what the page
//! shows as that step's text.
//!
#![doc = include_str!("form.md")]
//!
//! The marked step is the one step whose Effect item holds [`MARK`] as a whole word between its
//! commas. The header row that [`EFFECT`] names repeats the word for the whole runbook and marks
//! no step: [`read`] holds it to the step the Effect items mark. Every number of a [`Runbook`] is
//! read from the text.
//!
//! [`step_span`] and [`field_span`] cut raw lines for other readers of a runbook's text and hold
//! a text to no form: a step runs from the one line that opens with `### Step N: ` to the next
//! line that opens with `#`, or to the text's end, and an item of a step from behind
//! `- **Name:** ` at a line's start to the next line that opens with `- **`, or to the step's
//! end. [`read`] calls neither.

use std::fmt;
use std::ops::Range;

use super::form::{EFFECT_ITEM, Line, Pass, REVISION};
use crate::readiness::EFFECT;

/// The word an Effect item holds for the step that two persons decide.
pub const MARK: &str = "TWO-PERSON-REQUIRED";

/// The label of the item that names a step's role slots.
const ACTION: &str = "Action";

/// The most steps of a runbook and the most code spans of an Action item that [`read`] takes:
/// each role slot is held to each other, so the second bound caps a reading at 256 comparisons
/// a name.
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

/// One step's heading: its number and its title, the heading's text behind `### Step N: `.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step<'a> {
    pub number: u64,
    pub title: &'a str,
}

/// `steps` holds every step in source order, numbered consecutively from 1. `slots` stores
/// each distinct name inside the role-slot braces of the marked step's Action item, in order
/// of first appearance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runbook<'a> {
    pub revision: u64,
    pub steps: Vec<Step<'a>>,
    pub marked: u64,
    pub slots: Vec<&'a str>,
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

/// `lines` splits `text` at each line end: a line feed, a carriage return with a line feed
/// behind it, and a carriage return alone, as a page's renderer ends a line. The last line
/// needs no line end, and a text that ends with one holds no line behind it.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let (line, behind) = rest.split_at(rest.find(['\n', '\r']).unwrap_or(rest.len()));
        let end = match behind.strip_prefix("\r\n") {
            Some(_) => 2,
            None => usize::from(!behind.is_empty()),
        };
        rest = &behind[end..];
        Some(line)
    })
}

/// `classes` holds the whole of `text` to the strict form and returns, in order, the lines the
/// reader reads: the header table's rows, the step headings and the lines of the steps' items.
///
/// # Errors
///
/// `classes` returns `line N: ` and the construct of the first line the form refuses, N counted
/// from 1.
fn classes(text: &str) -> Result<Vec<Line<'_>>, String> {
    let (mut pass, mut read, mut count) = (Pass::default(), Vec::new(), 0_usize);
    for line in lines(text) {
        count += 1;
        let class = pass.class(line);
        match class.map_err(|construct| format!("line {count}: {construct}"))? {
            Line::Empty | Line::Title | Line::Paragraph | Line::Table(None) => {}
            class => read.push(class),
        }
    }
    let end = pass.end();
    end.map_err(|construct| format!("line {}: {construct}", count.max(1)))?;
    Ok(read)
}

/// `number` reads `digits` as a decimal number of ASCII digits alone.
fn number(digits: &str) -> Option<u64> {
    let plain = digits.bytes().all(|byte| byte.is_ascii_digit());
    plain.then(|| digits.parse().ok()).flatten()
}

/// `slot` is the name of the role slot `name` writes: the text inside its braces.
pub(super) fn slot(name: &str) -> Option<&str> {
    name.strip_prefix('{')?.strip_suffix('}')
}

/// A code span in braces is a role slot, and `slots` reads each of the Action item's lines
/// `action`, in the order of first appearance. A code span without a brace is ordinary text of
/// the item. The form pairs the backticks of each line, so the pieces between them alternate:
/// prose, a code span, prose, and so on.
fn slots<'a>(action: &[&'a str]) -> Result<Vec<&'a str>, String> {
    let mut slots = Vec::new();
    let spans = action
        .iter()
        .flat_map(|line| line.split('`').skip(1).step_by(2));
    for (count, name) in spans.enumerate() {
        if count == MOST {
            return Err(format!("it holds more than {MOST} backticked names"));
        }
        if !name.contains(['{', '}']) {
            continue;
        }
        // A blank inside the braces could write one handle in two spellings that the page
        // shows alike, so a name is of visible characters alone.
        let formed = |slot: &&str| {
            let visible = slot.bytes().all(|byte| byte.is_ascii_graphic());
            !slot.is_empty() && visible && !slot.contains(['{', '}'])
        };
        let shown = slot(name).unwrap_or(name);
        let Some(slot) = slot(name).filter(formed) else {
            return Err(format!(
                "the name `{shown}` is empty, holds a character that is no visible ASCII one or \
                 holds a brace that is no role slot's pair"
            ));
        };
        if !slots.contains(&slot) {
            slots.push(slot);
        }
    }
    if slots.is_empty() {
        return Err("it names no role slot".to_owned());
    }
    for (index, name) in slots.iter().enumerate() {
        let same = |other: &&&str| name.eq_ignore_ascii_case(other);
        if let Some(other) = slots[index + 1..].iter().find(same) {
            return Err(format!(
                "the role slots `{name}` and `{other}` are one handle in two spellings"
            ));
        }
    }
    Ok(slots)
}

/// `marks` is whether the Effect item `effect` holds [`MARK`] as a whole word between its
/// commas, or `None` where it holds the word inside a longer one.
fn marks(effect: &str) -> Option<bool> {
    let words = effect.split(',');
    let whole = words.filter(|word| word.trim_matches(' ') == MARK).count();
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
    let ahead = effect[..at].trim_end_matches(' ');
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

/// What [`read`] takes of one step: its title, the text of its Effect item and the lines of
/// its Action item.
struct Body<'a> {
    title: &'a str,
    effect: Option<&'a str>,
    action: Vec<&'a str>,
}

/// `read` reads the header rows, the steps and the marked step of the runbook `text`, whose
/// lines end as [`lines`] reads them.
///
/// # Errors
///
/// `read` returns one sentence where the text gives no single reading. A text outside the
/// strict form is refused first, over the whole text and ahead of any reading, by `line N: `
/// and the construct of the form's table. A text in the form is refused where it holds more
/// than [`MOST`] steps or code spans of the marked step's Action item, no header row `Revision`
/// or [`EFFECT`], a revision that is no number, a step with no Effect item or with one that
/// holds [`MARK`] inside a longer word, no marked step or more than one, a header row
/// [`EFFECT`] that does not hold [`MARK`] once, whole, with ` (step N,` or ` (step N)` behind
/// it for the marked step's number, and a marked step with no Action item, with a code span of
/// that item that holds a brace and is no `{name}` of visible characters, with no role slot at
/// all, or with two role slots that are one handle.
pub fn read(text: &str) -> Result<Runbook<'_>, String> {
    let (mut revision, mut repeat) = (None, None);
    let mut steps: Vec<Body<'_>> = Vec::new();
    // Whether the item at hand is an Action item.
    let mut action = false;
    for line in classes(text)? {
        match (line, steps.last_mut()) {
            (Line::Table(Some((REVISION, content))), _) => revision = Some(content),
            (Line::Table(Some((EFFECT, content))), _) => repeat = Some(content),
            (Line::Heading(title), _) => {
                action = false;
                steps.push(Body {
                    title,
                    effect: None,
                    action: Vec::new(),
                });
            }
            (Line::Item(EFFECT_ITEM, text), Some(step)) => {
                (action, step.effect) = (false, Some(text));
            }
            (Line::Item(label, text), Some(step)) => {
                action = label == ACTION;
                step.action.extend(action.then_some(text));
            }
            (Line::Further(text), Some(step)) if action => step.action.push(text),
            _ => {}
        }
    }
    if steps.len() > MOST {
        return Err(format!("it holds more than {MOST} steps"));
    }
    let absent = |name: &str| format!("the header table holds no row `{name}`");
    let revision = revision.ok_or_else(|| absent(REVISION))?;
    let revision = number(revision)
        .ok_or_else(|| format!("the header row `{REVISION}` reads `{revision}`, no number"))?;
    let repeat = repeat.ok_or_else(|| absent(EFFECT))?;
    let mut marked = Vec::new();
    for (number, step) in (1_u64..).zip(&steps) {
        let effect = step.effect;
        let effect = effect.ok_or_else(|| format!("step {number} holds no Effect item"))?;
        match marks(effect) {
            Some(true) => marked.push((number, step)),
            Some(false) => {}
            None => {
                return Err(format!(
                    "the Effect item of step {number} holds {MARK} inside a longer word"
                ));
            }
        }
    }
    let [(marked, step)] = marked[..] else {
        let marked: Vec<u64> = marked.iter().map(|(number, _)| *number).collect();
        return Err(format!(
            "the steps whose Effect item holds {MARK} are {marked:?}, and one step is marked"
        ));
    };
    if stated(repeat) != Some(marked) {
        return Err(format!(
            "the header row `{EFFECT}` does not read `{MARK} (step {marked}` once, closed by a \
             comma or a bracket, and step {marked}'s Effect item holds the word"
        ));
    }
    if step.action.is_empty() {
        return Err(format!("step {marked} holds no Action item"));
    }
    let slots = slots(&step.action)
        .map_err(|reason| format!("the Action item of step {marked}: {reason}"))?;
    let steps = (1_u64..).zip(&steps);
    let steps = steps.map(|(number, step)| Step {
        number,
        title: step.title,
    });
    Ok(Runbook {
        revision,
        steps: steps.collect(),
        marked,
        slots,
    })
}

#[cfg(test)]
#[path = "runbook_tests.rs"]
mod tests;
