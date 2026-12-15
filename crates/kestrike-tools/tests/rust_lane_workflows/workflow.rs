//! [`read`] reads `\r\n` and `\r` as `\n`, as Python reads a file opened as text. The readers other
//! than [`run_values`] break lines by the rules of Python's `str`; [`run_values`] breaks lines at
//! line feeds alone, strips a block's lines by Python's rules and a plain value of its spaces and
//! tabs.

use std::sync::LazyLock;

use kestrike_tools::classes::compiled;
use kestrike_tools::text::{Text, is_space, newlines, strip_str};
use regex::Regex;

use crate::pre_push_checks::push::top;

pub const WORKFLOW: &str = ".github/workflows/agent-checks.yml";
pub const HARDWARE_WORKFLOW: &str = ".github/workflows/hardware.yml";

/// The lanes that a workflow step starts as `scripts/rust-lane.sh <lane>`, one step each.
pub const LANES: [&str; 27] = [
    "preflight",
    "workspace",
    "campaigns",
    "search",
    "fuzz-smoke",
    "long-run",
    "search-nightly",
    "isa-x86-64",
    "isa-aarch64",
    "loom",
    "miri",
    "asan",
    "qemu",
    "sweep",
    "rc11",
    "verus",
    "genmc",
    "kani",
    "tlc",
    "quint",
    "fuzz",
    "quarantine",
    "hardware",
    "fis",
    "barriers",
    "tag-compare-x86-64",
    "tag-compare-aarch64",
];

/// The jobs that need a native AArch64 host, and their runner selectors.
pub const AARCH64: [(&str, &str); 3] = [
    (
        "barriers",
        "[self-hosted, linux, arm64, kestrike-aarch64-native]",
    ),
    (
        "isa-aarch64",
        "[self-hosted, linux, arm64, kestrike-isa-aarch64]",
    ),
    (
        "tag-compare-aarch64",
        "[self-hosted, linux, arm64, kestrike-aarch64-native]",
    ),
];

/// The jobs that run on a GitHub-hosted runner on every event.
pub const HOSTED: [&str; 4] = ["comment-policy", "lane-script", "rust-format", "rust-gate"];

/// The jobs that run on a dedicated host, and their runner selectors.
pub const DEDICATED: [(&str, &str); 3] = [
    (
        "hardware",
        "[self-hosted, linux, \"${{ matrix.arch }}\", kestrike-hardware]",
    ),
    ("fis", "[self-hosted, linux, x64, kestrike-fis]"),
    (
        "isa-x86-64",
        "[self-hosted, linux, x64, kestrike-isa-x86-64]",
    ),
];

/// Jobs for these lanes verify the checker the runner provides.
pub const CHECKER_LANES: [&str; 1] = ["rc11"];

pub static RUST_LANES: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    LANES
        .into_iter()
        .filter(|lane| !CHECKER_LANES.contains(lane))
        .collect()
});

/// A lane whose cases run in a job other than the one that judges them, and that job.
pub const RUNNERS: [(&str, &str); 1] = [("quint", "quint-shard")];

/// The minutes a lane's job keeps above the sum of its steps' deadlines.
pub const MARGIN_MINUTES: i128 = 10;

pub type AddedStep = (&'static str, &'static [&'static str]);

/// For each job, the steps it runs beside its lane, each with the deadline constants of
/// `scripts/rust-lane.sh` that the step's budget covers.
pub const ADDED_STEPS: [(&str, &[AddedStep]); 1] = [(
    "isa-aarch64",
    &[
        (
            "tsan",
            &[
                "TSAN_BUILD_MINUTES",
                "TSAN_RUN_MINUTES",
                "TSAN_CONTROL_MINUTES",
            ],
        ),
        ("litmus", &["LITMUS_BUILD_MINUTES", "LITMUS_RUN_MINUTES"]),
    ],
)];

pub const NAME: &str = r"[\p{L}\p{N}_-]";

/// `runner` returns the job that runs `lane`'s cases: the job of `lane`'s [`RUNNERS`] pair, or `lane` where
/// no pair names it.
pub fn runner(lane: &str) -> &str {
    RUNNERS
        .iter()
        .find(|(name, _)| *name == lane)
        .map_or(lane, |(_, job)| job)
}

/// `pinned_runner` gives the `runs-on` selector that [`DEDICATED`] or [`AARCH64`] pins for `job`.
pub fn pinned_runner(job: &str) -> Option<&'static str> {
    DEDICATED
        .iter()
        .chain(AARCH64.iter())
        .find(|(name, _)| *name == job)
        .map(|(_, selector)| *selector)
}

/// # Panics
///
/// `read` panics with the path when the checkout's file at `path` cannot be read as UTF-8.
pub fn read(path: &str) -> String {
    let path = top().join(path);
    newlines(
        std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{} reads as UTF-8: {error}", path.display())),
    )
}

/// `lines` breaks `text` where `str.splitlines()` does.
pub fn lines(text: &str) -> Vec<String> {
    Text::from(text)
        .splitlines()
        .iter()
        .map(|line| line.to_str().expect("a line of a str is UTF-8").to_owned())
        .collect()
}

/// `Keyed` keeps names in insertion order; [`Keyed::insert`] with an existing name replaces its value
/// in place.
#[derive(Debug, Default)]
pub struct Keyed(Vec<(String, String)>);

impl Keyed {
    pub fn insert(&mut self, name: String, value: String) {
        match self.0.iter_mut().find(|(stands, _)| *stands == name) {
            Some(entry) => entry.1 = value,
            None => self.0.push((name, value)),
        }
    }

    pub fn find(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(stands, _)| stands == name)
            .map(|(_, value)| value.as_str())
    }

    /// # Panics
    ///
    /// `get` panics with `name` when no entry has that name.
    pub fn get(&self, name: &str) -> &str {
        self.find(name)
            .unwrap_or_else(|| panic!("the map holds no job or lane {name}"))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(name, _)| name.as_str())
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
    }

    /// `union` keeps `self`'s names in order, takes `other`'s value for a shared name in its place, and
    /// appends `other`'s new names in `other`'s order.
    pub fn union(mut self, other: Self) -> Self {
        for (name, value) in other.0 {
            self.insert(name, value);
        }
        self
    }
}

/// `workflow_jobs` cuts the text behind the first `\njobs:\n` into lines. A line of two spaces, a name and
/// a colon opens a job, and each later line joins the open job's body, so a body keeps its indentation and
/// runs to the next header. A second header of a name empties that job's body.
pub fn workflow_jobs(text: &str) -> Keyed {
    static HEADER: LazyLock<Regex> = LazyLock::new(|| compiled(&format!("^  ({NAME}+):$")));
    let mut jobs = Keyed::default();
    let mut open: Option<(String, Vec<String>)> = None;
    let rest = text.split_once("\njobs:\n").map_or("", |(_, rest)| rest);
    for line in lines(rest) {
        if let Some(found) = HEADER.captures(&line) {
            if let Some((name, body)) = open.take() {
                jobs.insert(name, body.join("\n"));
            }
            open = Some((found[1].to_owned(), Vec::new()));
        } else if let Some((_, body)) = &mut open {
            body.push(line);
        }
    }
    if let Some((name, body)) = open {
        jobs.insert(name, body.join("\n"));
    }
    jobs
}

/// A value of a `run` key that stands on an item of a `steps` sequence, or the text of a step or a
/// `steps:` value that the reader refuses to place, with the reader's judgment of its form.
#[derive(Debug, PartialEq, Eq)]
pub struct RunValue {
    /// A plain value with the spaces and tabs around it dropped, joined by one space to the
    /// stripped lines that continue it; a folded block's lines, stripped by Python's rules and with
    /// the blank ones dropped, joined by one space; a literal block's stripped lines joined by line
    /// feeds; the text behind a step or a `steps:` key of a form the reader refuses to place.
    pub text: String,
    /// Why the reader refuses the value's form, or `None` for a sound value.
    pub refusal: Option<&'static str>,
}

impl RunValue {
    /// `command` returns the text of a sound value.
    ///
    /// # Errors
    ///
    /// `command` returns the refusal of a value of another form.
    pub fn command(&self) -> Result<&str, &'static str> {
        self.refusal.map_or(Ok(self.text.as_str()), Err)
    }

    /// `placed` holds for a value of a `run` key, and fails for the text of a step or of a
    /// `steps:` value that the reader refuses to place.
    pub fn placed(&self) -> bool {
        !self
            .refusal
            .is_some_and(|refusal| UNPLACED.contains(&refusal))
    }
}

/// A step written as a flow collection or as an alias.
const FLOW_STEP: &str = "a step of a flow or alias form";

/// A `steps:` key with text behind its colon other than a comment: an anchor, an alias, a tag, a
/// flow sequence or a scalar. The reader holds every key named `steps` to this rule.
const OTHER_STEPS: &str = "a steps key with a value behind its colon";

/// The refusals of a text whose run keys the reader cannot find.
const UNPLACED: [&str; 2] = [FLOW_STEP, OTHER_STEPS];

/// The characters that open a plain value's text where YAML reads a quoted scalar, a tag, an
/// anchor, an alias, a flow collection or its separator or end, a comment, a directive or a
/// reserved indicator.
const INDICATORS: [char; 14] = [
    '"', '\'', '!', '&', '*', '{', '[', '%', '@', '`', '#', ',', ']', '}',
];

/// The `steps` sequence that [`run_values`] reads: the column of its `steps:` key, the column of
/// its items' dashes, which the first item fixes, and the column of the keys of the item it read
/// last, which a bare `-` leaves to the next deeper line.
struct Sequence {
    key: usize,
    dash: Option<usize>,
    keys: Option<usize>,
}

impl Sequence {
    /// `admits` holds where an item of the sequence may stand at `indent`: any column before the
    /// first item, the column of the first item's dash behind it.
    fn admits(&self, indent: usize) -> bool {
        self.dash.is_none_or(|dash| dash == indent)
    }

    /// `holds` tells whether a line at `indent` stays inside the sequence: a line deeper than the
    /// key, or an item at the key's own column where the sequence [`admits`](Self::admits) one.
    fn holds(&self, indent: usize, item: Option<&str>) -> bool {
        indent > self.key || (indent == self.key && item.is_some() && self.admits(indent))
    }

    /// `entry` returns the column and the text of a key of the sequence's own item on the line:
    /// the key behind an item's dash, or a key at the column of the open item's keys.
    fn entry<'a>(
        &mut self,
        indent: usize,
        rest: &'a str,
        item: Option<&'a str>,
    ) -> Option<(usize, &'a str)> {
        if let Some(entry) = item {
            if !self.admits(indent) {
                return None;
            }
            self.dash = Some(indent);
            let content = unpropertied(entry);
            let column = indent + rest.len() - content.len();
            let opens = !content.is_empty() && !content.starts_with('#');
            self.keys = opens.then_some(column);
            return Some((column, content));
        }
        if self.dash.is_none_or(|dash| indent <= dash) {
            return None;
        }
        let keys = *self.keys.get_or_insert(indent);
        (keys == indent).then(|| {
            let content = unpropertied(rest);
            (indent + rest.len() - content.len(), content)
        })
    }
}

/// `item` returns the text behind the dash of a sequence item, `-` and its spaces, or `None` for a
/// line of another form.
fn item(rest: &str) -> Option<&str> {
    rest.strip_prefix('-')
        .filter(|behind| behind.is_empty() || behind.starts_with(' '))
        .map(|behind| behind.trim_start_matches(' '))
}

/// `unpropertied` returns `text` behind the node properties that open it, each an anchor `&name`
/// or a tag `!tag` with the spaces and tabs behind it.
fn unpropertied(text: &str) -> &str {
    let mut rest = text;
    while rest.starts_with(['&', '!']) {
        let end = rest.find([' ', '\t']).unwrap_or(rest.len());
        rest = rest[end..].trim_start_matches([' ', '\t']);
    }
    rest
}

/// `behind_key` returns the value behind `name` spelled plain, in single or in double quotes, with
/// any spaces ahead of its colon, where a space, a tab or the line's end follows the colon. The value
/// keeps no space or tab ahead of its text.
fn behind_key<'a>(entry: &'a str, name: &str) -> Option<&'a str> {
    let behind = [name.to_owned(), format!("'{name}'"), format!("\"{name}\"")]
        .iter()
        .find_map(|key| entry.strip_prefix(key.as_str()))?
        .trim_start_matches(' ')
        .strip_prefix(':')?;
    let value = behind.trim_start_matches([' ', '\t']);
    (value.len() < behind.len() || behind.is_empty()).then_some(value)
}

/// `run_values` returns, in line order, the value of each `run` key of an item of a `steps` sequence:
/// the key behind the item's dash, or on a line at the column of the item's keys, spelled plain or
/// quoted. A `steps:` line opens the sequence, and the next line indented no deeper than its key
/// closes it, unless that line is an item at the key's column that the sequence admits; blank and
/// comment lines leave it open. A `run` key at another column, as one under a step's `env`, belongs
/// to no step. A step written as a flow collection or an alias, and a `steps:` key whose value
/// stands on its own line, give a value whose refusal says so. The reader splits `text` at line
/// feeds alone, so every other line break stays inside its line.
///
/// A sound value is a plain value on its key's line, or a `>-` block whose lines share the indentation
/// of its first line, hold no blank line, and open with no white space behind that indentation. No
/// line of a sound value holds white space outside ASCII: of white space, Bash splits words at a
/// space, a tab and a line feed alone, so a no-break space joins the words beside it.
pub fn run_values(text: &str) -> Vec<RunValue> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut values = Vec::new();
    let mut sequence: Option<Sequence> = None;
    for (index, line) in lines.iter().enumerate() {
        let indent = spaces(line);
        let rest = &line[indent..];
        if strip_str(rest).is_empty() || rest.starts_with('#') {
            continue;
        }
        let item = item(rest);
        if let Some(open) = sequence.as_mut().filter(|open| open.holds(indent, item)) {
            let Some((column, entry)) = open.entry(indent, rest, item) else {
                continue;
            };
            if item.is_some() && entry.starts_with(['{', '[', '*']) {
                values.push(refused(entry, FLOW_STEP));
            } else if let Some(value) = behind_key(entry, "run") {
                values.push(run_value(&lines[index + 1..], column, value));
            }
            continue;
        }
        sequence = None;
        let Some(tail) = behind_key(rest, "steps") else {
            continue;
        };
        if tail.is_empty() || tail.starts_with('#') {
            sequence = Some(Sequence {
                key: indent,
                dash: None,
                keys: None,
            });
        } else {
            values.push(refused(tail, OTHER_STEPS));
        }
    }
    values
}

fn refused(text: &str, refusal: &'static str) -> RunValue {
    RunValue {
        text: text.to_owned(),
        refusal: Some(refusal),
    }
}

/// `run_value` reads the value that follows a `run` key at `column`: `value` on the key's line and
/// the lines of `below` up to the first line that is no blank line and is indented no deeper than
/// `column`.
fn run_value(below: &[&str], column: usize, value: &str) -> RunValue {
    let mut body: Vec<&str> = below
        .iter()
        .copied()
        .take_while(|line| strip_str(line).is_empty() || spaces(line) > column)
        .collect();
    while body.last().is_some_and(|line| strip_str(line).is_empty()) {
        body.pop();
    }
    let words: Vec<&str> = body.iter().map(|line| strip_str(line)).collect();
    let style = value
        .chars()
        .next()
        .filter(|first| matches!(first, '|' | '>'));
    let value = if style.is_none() {
        value.trim_end_matches([' ', '\t'])
    } else {
        value
    };
    let text = if style == Some('|') {
        words.join("\n")
    } else {
        let own = style.is_none().then_some(value);
        own.into_iter()
            .chain(words.iter().copied())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let marked = value.starts_with(INDICATORS)
        || ["-", "?", ":"].iter().any(|mark| {
            value
                .strip_prefix(mark)
                .is_some_and(|behind| behind.is_empty() || behind.starts_with([' ', '\t']))
        });
    let outside = |line: &str| line.chars().any(|c| !c.is_ascii() && is_python_space(c));
    let first = body.first().map_or(0, |line| spaces(line));
    let refusal = if style.is_none() && !body.is_empty() {
        Some("the run value continues on a deeper line")
    } else if style.is_none() && marked {
        Some("the run value opens with a YAML indicator")
    } else if style.is_some() && value != ">-" {
        Some("the run block is no `>-` block")
    } else if words.iter().any(|word| word.is_empty()) {
        Some("a blank line stands inside the run block")
    } else if body.iter().any(|line| spaces(line) != first) {
        Some("a continuation line is indented other than the block's first line")
    } else if body
        .iter()
        .any(|line| line[spaces(line)..].starts_with(is_python_space))
    {
        Some("a content line opens with whitespace behind the block's spaces")
    } else if outside(value) || body.iter().any(|line| outside(line)) {
        Some("a line of the run value holds white space outside ASCII")
    } else {
        None
    };
    RunValue { text, refusal }
}

/// `spaces` counts the ASCII spaces that open `line`.
fn spaces(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// `receipt_credit` returns the command of the step `Obligation receipt and credit` of `job` in
/// [`WORKFLOW`], read from the job's body, which [`workflow_jobs`] breaks by Python's line rules.
///
/// # Panics
///
/// `receipt_credit` panics where the job holds no such step or two, where the step holds another
/// count of run values than one, and where [`run_values`] refuses the value or reads it empty.
#[cfg(target_os = "linux")]
pub(crate) fn receipt_credit(job: &str) -> String {
    const CREDIT: &str = "\n      - name: Obligation receipt and credit\n";
    let jobs = workflow_jobs(&read(WORKFLOW));
    let mut steps = jobs.get(job).split(CREDIT).skip(1);
    let body = steps
        .next()
        .unwrap_or_else(|| panic!("{job} has a credit step"));
    assert!(steps.next().is_none(), "{job} has one credit step");
    let step = body.split_once("\n      - ").map_or(body, |(step, _)| step);
    let [value]: [RunValue; 1] = run_values(&format!("    steps:{CREDIT}{step}"))
        .try_into()
        .unwrap_or_else(|_| panic!("{job}'s credit step has one run command"));
    let command = value
        .command()
        .unwrap_or_else(|refusal| panic!("{job}'s credit step: {refusal}: {body}"));
    assert!(!command.is_empty(), "{job}: {body}");
    command.to_owned()
}

pub fn lane_calls(text: &str) -> impl Iterator<Item = &str> {
    static LANE: LazyLock<Regex> =
        LazyLock::new(|| compiled(&format!(r"scripts/rust-lane\.sh[ \t]+({NAME}+)")));
    LANE.captures_iter(text)
        .map(|found| found.get(1).expect("the pattern has one group").as_str())
}

/// `lane_commands` maps lanes of [`LANES`] to the [`run_values`] of the steps that start them. The
/// first `scripts/rust-lane.sh <name>` of a value names its lane.
///
/// # Errors
///
/// `lane_commands` refuses a step that [`run_values`] cannot place, a lane whose step's value
/// [`run_values`] refuses, with the reason, a lane that two values start, and a value that calls a
/// lane behind its first call of the lane script.
pub fn lane_commands(text: &str) -> Result<Keyed, String> {
    let mut commands = Keyed::default();
    for value in run_values(text) {
        if let Some(refusal) = value.refusal.filter(|_| !value.placed()) {
            return Err(format!(
                "a step the run reader cannot place, {refusal}: {}",
                value.text
            ));
        }
        let mut calls = lane_calls(&value.text);
        let first = calls.next();
        if let Some(behind) = calls.find(|call| LANES.contains(call)) {
            return Err(format!(
                "a run value calls the lane {behind} behind its first call"
            ));
        }
        let Some(lane) = first.filter(|lane| LANES.contains(lane)) else {
            continue;
        };
        let command = value
            .command()
            .map_err(|refusal| format!("the step of the lane {lane}: {refusal}"))?;
        if commands.find(lane).is_some() {
            return Err(format!("two run values start the lane {lane}"));
        }
        commands.insert(lane.to_owned(), command.to_owned());
    }
    Ok(commands)
}

/// `checkout_lane_commands` is [`lane_commands`] over the checkout's [`WORKFLOW`] and
/// [`HARDWARE_WORKFLOW`] read as one text.
///
/// # Panics
///
/// `checkout_lane_commands` panics with the refusal where [`lane_commands`] refuses the two files,
/// and where [`read`] panics on either file.
#[track_caller]
pub fn checkout_lane_commands() -> Keyed {
    match lane_commands(&(read(WORKFLOW) + &read(HARDWARE_WORKFLOW))) {
        Ok(commands) => commands,
        Err(refusal) => panic!("the workflows' lane steps: {refusal}"),
    }
}

fn mapping(lines: &[String], indent: usize) -> Result<Keyed, String> {
    static KEY: LazyLock<Regex> = LazyLock::new(|| {
        compiled(r#"^(?:([A-Za-z0-9_-]+)|'([A-Za-z0-9_-]+)'|"([A-Za-z0-9_-]+)")(?::$|: +(.*)$)"#)
    });
    let mut entries: Vec<(String, String, Vec<&str>)> = Vec::new();
    for line in lines {
        let depth = spaces(line);
        let rest = &line[depth..];
        if rest.is_empty() {
            if let Some(open) = entries.last_mut() {
                open.2.push("");
            }
            continue;
        }
        if rest.starts_with(is_python_space) {
            return Err(format!(
                "{line:?} is indented by another character than a space"
            ));
        }
        if depth > indent {
            let Some(open) = entries.last_mut() else {
                return Err(format!("{line:?} stands ahead of the first key"));
            };
            open.2.push(line);
        } else if rest.starts_with('#') {
            continue;
        } else if depth < indent {
            return Err(format!(
                "{line:?} is indented by fewer than {indent} spaces"
            ));
        } else {
            let Some(found) = KEY.captures(rest) else {
                return Err(format!("{line:?} holds a key of another form"));
            };
            let name = (1..=3)
                .find_map(|group| found.get(group))
                .expect("one form of the key matched")
                .as_str();
            if entries.iter().any(|(stands, _, _)| stands == name) {
                return Err(format!("{line:?} repeats the key {name}"));
            }
            let value = found.get(4).map_or("", |value| value.as_str());
            entries.push((name.to_owned(), strip_str(value).to_owned(), Vec::new()));
        }
    }
    let mut keyed = Keyed::default();
    for (name, value, mut nested) in entries {
        while nested.last().is_some_and(|line| line.is_empty()) {
            nested.pop();
        }
        let value = if value == ">-" {
            folded(&nested)?
        } else if nested.is_empty() {
            value
        } else {
            format!("{value}\n{}", nested.join("\n"))
        };
        keyed.insert(name, value);
    }
    Ok(keyed)
}

fn folded(nested: &[&str]) -> Result<String, String> {
    let Some(depth) = nested
        .iter()
        .find(|line| !line.is_empty())
        .map(|line| spaces(line))
    else {
        return Ok(String::new());
    };
    let mut value = String::new();
    let mut empty = 0;
    let mut before: Option<bool> = None;
    for line in nested {
        if line.is_empty() {
            empty += 1;
            continue;
        }
        if spaces(line) < depth {
            return Err(format!(
                "{line:?} is indented by fewer spaces than its folded value"
            ));
        }
        let text = &line[depth..];
        let deeper = text.starts_with(' ');
        match before {
            Some(false) if !deeper && empty == 0 => value.push(' '),
            Some(false) if !deeper => value.push_str(&"\n".repeat(empty)),
            Some(_) => value.push_str(&"\n".repeat(empty + 1)),
            None => value.push_str(&"\n".repeat(empty)),
        }
        value.push_str(text);
        empty = 0;
        before = Some(deeper);
    }
    Ok(value)
}

fn is_python_space(c: char) -> bool {
    is_space(u32::from(c))
}

pub fn job_keys(job: &str) -> Result<Keyed, String> {
    mapping(&lines(job), 4)
}

pub fn workflow_keys(workflow: &str) -> Result<Keyed, String> {
    mapping(&lines(workflow), 0)
}

/// `steps` returns the steps under the key `steps` of the job body `job`, in order, each as the
/// [`mapping`] of its keys.
///
/// # Errors
///
/// `steps` reports a missing `steps` key. For malformed input lines, the error identifies the line and
/// the reason for rejection.
pub fn steps(job: &str) -> Result<Vec<Keyed>, String> {
    let body = job_keys(job)?;
    let sequence = body.find("steps").ok_or("the job holds no key steps")?;
    let mut found: Vec<Vec<String>> = Vec::new();
    for line in lines(sequence).into_iter().skip(1) {
        if let Some(first) = line.strip_prefix("      - ") {
            found.push(vec![format!("        {first}")]);
        } else if let Some(open) = found
            .last_mut()
            .filter(|_| line.starts_with("        ") || strip_str(&line).is_empty())
        {
            open.push(line);
        } else if strip_str(&line).is_empty() || strip_str(&line).starts_with('#') {
            continue;
        } else {
            return Err(format!("{line:?} under steps stands outside every step"));
        }
    }
    found.iter().map(|step| mapping(step, 8)).collect()
}

/// `rust_jobs` maps each lane of [`RUST_LANES`], in that order, to the body of the job [`runner`] names for
/// it, and omits a lane whose job `text` lacks.
pub fn rust_jobs(text: &str) -> Keyed {
    let jobs = workflow_jobs(text);
    let mut found = Keyed::default();
    for lane in RUST_LANES.iter() {
        if let Some(body) = jobs.find(runner(lane)) {
            found.insert((*lane).to_owned(), body.to_owned());
        }
    }
    found
}
