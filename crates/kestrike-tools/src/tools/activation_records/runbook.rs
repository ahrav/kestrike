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
//! [`read`] cuts raw lines and reads no Markdown beside them, so it refuses a text that could
//! hide a line from a reader of the rendered page: one that holds `<!--` or a line that opens a
//! fenced block. The header rows are read from the text's first table alone, the first run of
//! lines that open with `|`.

use std::fmt;
use std::ops::Range;

use crate::readiness::{EFFECT, same_person};
use crate::text::{Text, is_space};

/// The word an Effect item holds for the step that two persons decide.
pub const MARK: &str = "TWO-PERSON-REQUIRED";

/// The most steps of a runbook and the most backticked names of an Action item that [`read`]
/// takes: each step's items are cut from the whole text and each name is held to each other, so
/// the two bounds keep a reading near the text's own size.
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
/// without its braces, and every other name is a person. The two lists hold one name or more
/// between them, and no two of their names are one handle under
/// [`same_person`](crate::readiness::same_person).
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

/// `header` is the first table of `text`: the first run of lines that open with `|`.
fn header(text: &str) -> &str {
    let mut starts = line_starts(text);
    let table = |start: &usize| line_at(text, *start).starts_with('|');
    let Some(begin) = starts.by_ref().find(table) else {
        return "";
    };
    let end = starts.find(|start| !table(start)).unwrap_or(text.len());
    &text[begin..end]
}

/// `row` is the content of the row `name` of the header table `table`: the one line whose first
/// cell is `name`, read as `| {name} | Content |` and returned without its two ends.
fn row<'a>(table: &'a str, name: &str) -> Result<&'a str, String> {
    let cell = format!("| {name} |");
    let start =
        opening(table, &cell).map_err(|opened| format!("the header row `{name}`: {opened}"))?;
    line_at(table, start)[cell.len()..]
        .strip_prefix(' ')
        .and_then(|content| content.trim_end_matches(space).strip_suffix(" |"))
        .ok_or_else(|| format!("the header row `{name}` is no `| {name} | Content |`"))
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
/// place. A name padded with one blank at each end is read without the two, as the rendered
/// page shows it.
fn names(action: &str) -> Result<(Vec<&str>, Vec<&str>), String> {
    let (mut slots, mut persons) = (Vec::new(), Vec::new());
    let unclosed = || Err("a backtick opens no name that a second one closes".to_owned());
    // The pieces between backticks alternate: prose, a name, prose, and so on, ending in prose.
    let pieces: Vec<&str> = action.split('`').collect();
    if pieces.len().is_multiple_of(2) {
        return unclosed();
    }
    if pieces.len() / 2 > MOST {
        return Err(format!("it holds more than {MOST} backticked names"));
    }
    for name in pieces.iter().skip(1).step_by(2) {
        if name.trim_matches(space).is_empty() {
            return unclosed();
        }
        let padded = name
            .strip_prefix(' ')
            .and_then(|name| name.strip_suffix(' '));
        let name = padded.unwrap_or(name);
        let (name, list) = match slot(name) {
            Some(slot) => (slot, &mut slots),
            None => (name, &mut persons),
        };
        if name.is_empty() || name != name.trim_matches(space) || name.contains(['{', '}']) {
            return Err(format!(
                "the name `{name}` is empty, has white space at an end or holds a brace that is \
                 no role slot's pair"
            ));
        }
        if !list.contains(&name) {
            list.push(name);
        }
    }
    if slots.is_empty() && persons.is_empty() {
        return Err("it names no role slot and no person".to_owned());
    }
    // One handle in two spellings is one person, and a name is a role slot or a person.
    let all: Vec<&str> = slots.iter().chain(&persons).copied().collect();
    for (index, name) in all.iter().enumerate() {
        let same = |other: &&&str| same_person(&Text::from(*name), &Text::from(**other));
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
/// and line ends, or `None` where it holds the word inside a longer one alone.
fn marks(effect: &str) -> Option<bool> {
    let whole = effect
        .split([',', '\n'])
        .any(|word| word.trim_matches(space) == MARK);
    (whole || !effect.contains(MARK)).then_some(whole)
}

/// `stated` is the step number the row `effect` of the header states behind its one [`MARK`]:
/// the decimal number of ` (step N` that a `,` or a `)` closes.
fn stated(effect: &str) -> Option<u64> {
    let mut places = effect.match_indices(MARK);
    let (Some((at, _)), None) = (places.next(), places.next()) else {
        return None;
    };
    let behind = effect[at + MARK.len()..].strip_prefix(" (step ")?;
    let end = behind.find(|code: char| !code.is_ascii_digit())?;
    behind[end..]
        .starts_with([',', ')'])
        .then(|| number(&behind[..end]))
        .flatten()
}

/// `read` reads the header rows, the steps and the marked step of the runbook `text`.
///
/// # Errors
///
/// `read` returns one sentence where the text gives no single reading: a text that holds `<!--`
/// or a line that opens a fenced block, more than [`MOST`] steps or names of the Action item, a
/// header row `Revision` or [`EFFECT`] that stands no single time in the first table or is no
/// `| Name | Content |`, a revision that is no number, a line that opens with `### Step ` and is
/// no `### Step N: Title` with N one above the step before it and a title of more than white
/// space, a step with no single Effect item or with one that holds [`MARK`] inside a longer
/// word, no marked step or more than one, a header row [`EFFECT`] that does not hold [`MARK`]
/// once with ` (step N,` or ` (step N)` behind it for the marked step's number, and a marked step
/// with no single Action item, with a backtick that opens no name, with a name that is empty,
/// has white space at an end or holds a brace beside a role slot's pair, with no name at all, or
/// with two names that are one handle. White space is read by the crate's rule ([`space`]).
pub fn read(text: &str) -> Result<Runbook<'_>, String> {
    if text.contains("<!--") {
        return Err("it holds `<!--`, and a comment hides lines from the page's reader".to_owned());
    }
    let fenced = |line: &str| {
        ["```", "~~~"]
            .iter()
            .any(|fence| line.trim_start_matches(space).starts_with(fence))
    };
    if line_starts(text).any(|start| fenced(line_at(text, start))) {
        return Err(
            "a line opens a fenced block, whose lines the cuts would read as live".to_owned(),
        );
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
