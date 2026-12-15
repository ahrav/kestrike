//! The reader of a runbook: its header rows, its steps and the one step it marks for two persons.
//!
//! A step runs from the one line that opens with `### Step N: ` to the next line that opens with
//! `#`, or to the text's end, and an item of a step runs from behind `- **Name:** ` at a line's
//! start to the next line that opens with `- **`, or to the step's end. [`step_span`] and
//! [`field_span`] cut those two, and [`read`] reads each step and item through them.
//!
//! The marked step is the one step whose Effect item holds [`MARK`]. The header row that
//! [`EFFECT`] names repeats the word for the whole runbook and marks no step: [`read`] holds it to
//! the step the Effect items mark. Every number of a [`Runbook`] is read from the text.

use std::fmt;
use std::ops::Range;

use crate::readiness::EFFECT;

/// The word an Effect item holds for the step that two persons decide.
pub const MARK: &str = "TWO-PERSON-REQUIRED";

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
/// without white space at its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step<'a> {
    pub number: u64,
    pub title: &'a str,
}

/// What the checker reads of a runbook. `steps` holds every step in the text's order, numbered
/// from 1 with no gap. `slots` and `persons` are the backticked names of the marked step's Action
/// item in the order of their first places, each once: a name in braces is a role slot, held
/// without its braces, and every other name is a person.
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
/// `### Step {step}: ` to the next line that opens with `#`, or to the text's end.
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
/// end.
///
/// # Errors
///
/// `field_span` returns the count of lines that open with the item's name where it is not one.
pub fn field_span(step: &str, field: &str) -> Result<Range<usize>, Opened> {
    let name = format!("- **{field}:** ");
    let begin = opening(step, &name)? + name.len();
    Ok(begin..next_line(step, begin, "- **"))
}

/// `row` is the content of the header row `name`: the one line that opens with `| {name} | `,
/// without that lead and without the ` |` that closes it.
fn row<'a>(text: &'a str, name: &str) -> Result<&'a str, String> {
    let lead = format!("| {name} | ");
    let start =
        opening(text, &lead).map_err(|opened| format!("the header row `{name}`: {opened}"))?;
    let content = line_at(text, start)[lead.len()..].trim_end();
    Ok(content.strip_suffix(" |").unwrap_or(content))
}

/// `number` reads `digits` as a decimal number of ASCII digits alone.
fn number(digits: &str) -> Option<u64> {
    let plain = digits.bytes().all(|byte| byte.is_ascii_digit());
    plain.then(|| digits.parse().ok()).flatten()
}

/// `item` is the text of the item `field` of step `number`, each cut made by [`step_span`] and
/// [`field_span`].
fn item<'a>(text: &'a str, number: u64, field: &str) -> Result<&'a str, String> {
    let place = |opened| format!("the {field} item of step {number}: {opened}");
    let step = &text[step_span(text, &number.to_string()).map_err(place)?];
    Ok(&step[field_span(step, field).map_err(place)?])
}

/// `slot` is the name of the role slot `name` writes: the text inside its braces.
pub(super) fn slot(name: &str) -> Option<&str> {
    name.strip_prefix('{')?.strip_suffix('}')
}

/// `names` splits the backticked names of `action` into the role slots, each a name in braces
/// held without them, and the persons, every other name. Each name stands once, at its first
/// place.
fn names(action: &str) -> Result<(Vec<&str>, Vec<&str>), String> {
    let (mut slots, mut persons) = (Vec::new(), Vec::new());
    let unclosed = || Err("a backtick opens no name that a second one closes".to_owned());
    // The pieces between backticks alternate: prose, a name, prose, and so on, ending in prose.
    let pieces: Vec<&str> = action.split('`').collect();
    if pieces.len().is_multiple_of(2) {
        return unclosed();
    }
    for name in pieces.iter().skip(1).step_by(2) {
        let (name, list) = match slot(name) {
            Some(slot) => (slot, &mut slots),
            None => (*name, &mut persons),
        };
        if name.trim().is_empty() {
            return unclosed();
        }
        if !list.contains(&name) {
            list.push(name);
        }
    }
    if slots.iter().any(|slot| persons.contains(slot)) {
        return Err("a name stands both in braces and outside them".to_owned());
    }
    Ok((slots, persons))
}

/// `read` reads the header rows, the steps and the marked step of the runbook `text`.
///
/// # Errors
///
/// `read` returns one sentence where the text gives no single reading: a header row `Revision`
/// or [`EFFECT`] that stands no single time, a revision that is no number, a line that opens with
/// `### Step ` and is no `### Step N: Title` with N one above the step before it,
/// a step with no single Effect item, no marked step or more than one, a header row [`EFFECT`]
/// that does not hold [`MARK`] with ` (step N` behind it for the marked step's number, and a
/// marked step with no single Action item, with a backtick that opens no name, or with one name
/// both in braces and outside them.
pub fn read(text: &str) -> Result<Runbook<'_>, String> {
    let revision = row(text, "Revision")?;
    let revision = number(revision)
        .ok_or_else(|| format!("the header row `Revision` reads `{revision}`, no number"))?;
    let mut steps: Vec<Step<'_>> = Vec::new();
    for line in line_starts(text).map(|start| line_at(text, start)) {
        let Some(heading) = line.strip_prefix("### Step ") else {
            continue;
        };
        let number = u64::try_from(steps.len() + 1).unwrap_or(u64::MAX);
        match heading.split_once(": ") {
            Some((digits, title)) if digits == number.to_string() && !title.trim().is_empty() => {
                let title = title.trim_end();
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
        if item(text, step.number, "Effect")?.contains(MARK) {
            marked.push(step.number);
        }
    }
    let [marked] = marked[..] else {
        return Err(format!(
            "the steps whose Effect item holds {MARK} are {marked:?}, and one step is marked"
        ));
    };
    // A digit behind the stated number belongs to a longer one: `(step 90` names no step 9.
    let stated = format!("{MARK} (step {marked}");
    let agrees = row(text, EFFECT)?
        .split_once(&stated)
        .is_some_and(|(_, behind)| !behind.starts_with(|code: char| code.is_ascii_digit()));
    if !agrees {
        return Err(format!(
            "the header row `{EFFECT}` does not read `{stated}`, and step {marked}'s Effect item \
             holds the word"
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
