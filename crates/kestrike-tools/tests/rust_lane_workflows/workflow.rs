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
                "TSAN_BUILD_CELL_MINUTES",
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

/// A `run` value of a step in a job's `steps`, or a line the reader refuses to place.
#[derive(Debug, PartialEq, Eq)]
pub struct RunValue {
    /// The job whose `steps` hold the value, or the empty name for a line the reader refuses to
    /// place.
    pub job: String,
    pub step: String,
    /// The command text [`run_values`] reads from the value, or the text of a line it refuses to
    /// place.
    pub text: String,
    /// The reason the reader refuses the value's form; `None` where the reader accepts it.
    pub refusal: Option<&'static str>,
}

impl RunValue {
    pub fn command(&self) -> Result<&str, &'static str> {
        self.refusal.map_or(Ok(self.text.as_str()), Err)
    }

    pub fn hides(&self) -> bool {
        self.refusal
            .is_some_and(|refusal| UNPLACED.contains(&refusal) || OPAQUE.contains(&refusal))
    }
}

const FLOW_STEP: &str = "a step of a flow or alias form";

const OTHER_STEPS: &str = "a steps key with a value behind its colon";

const STEPS_BELOW: &str = "a steps value below its key of another form than a block sequence";

const OTHER_JOBS: &str = "a jobs key or a job with a value behind its colon";

const UNKEYED: &str = "a line of a form the reader cannot place";

const BEHIND_COMMENT: &str = "the run value continues behind a comment line";

const OPEN_VALUE: &str = "a value that leaves a quote or a flow collection open at its line's end";

const NAMED: &str = "a step name of another form than a plain or a quoted value on one line";

const SHELL: &str = "a step that names its shell";

const DEFAULT_SHELL: &str =
    "a defaults key that names the run shell or that the reader cannot read";

/// [`lane_commands`] rejects the entire text for any `UNPLACED` reason, regardless of lane,
/// because the set of `run` keys is uncertain.
const UNPLACED: [&str; 10] = [
    FLOW_STEP,
    OTHER_STEPS,
    STEPS_BELOW,
    OTHER_JOBS,
    UNKEYED,
    BEHIND_COMMENT,
    OPEN_VALUE,
    NAMED,
    SHELL,
    DEFAULT_SHELL,
];

const CONTINUED: &str = "the run value continues on a deeper line";

const MARKED: &str = "the run value opens with a YAML indicator";

const OPAQUE: [&str; 2] = [CONTINUED, MARKED];

/// In initial position, these characters signal YAML syntax or a reserved indicator.
const INDICATORS: [char; 14] = [
    '"', '\'', '!', '&', '*', '{', '[', '%', '@', '`', '#', ',', ']', '}',
];

pub fn foreign(text: &str) -> Option<char> {
    text.chars().find(|&c| {
        (c.is_control() && c != '\t' && c != '\n') || matches!(c, '\u{2028}' | '\u{2029}')
    })
}

fn split(line: &str) -> (usize, &str) {
    let indent = spaces(line);
    (indent, &line[indent..])
}

fn bare(rest: &str) -> bool {
    let text = rest.trim_start_matches([' ', '\t']);
    text.is_empty() || text.starts_with('#')
}

fn open(tail: &str) -> bool {
    tail.is_empty() || tail.starts_with('#')
}

fn item(rest: &str) -> Option<&str> {
    rest.strip_prefix('-')
        .filter(|behind| behind.is_empty() || behind.starts_with(' '))
        .map(|behind| behind.trim_start_matches(' '))
}

fn unpropertied(text: &str) -> &str {
    let mut rest = text;
    while rest.starts_with(['&', '!']) {
        let end = rest.find([' ', '\t']).unwrap_or(rest.len());
        rest = rest[end..].trim_start_matches([' ', '\t']);
    }
    rest
}

fn key(rest: &str) -> Option<(&str, &str)> {
    let rest = unpropertied(rest);
    let (name, behind) = match rest.chars().next()? {
        quote @ ('\'' | '"') => rest[1..].split_once(quote)?,
        _ => rest.split_at(
            rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .unwrap_or(rest.len()),
        ),
    };
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    let behind = behind.trim_start_matches([' ', '\t']).strip_prefix(':')?;
    let tail = behind.trim_start_matches([' ', '\t']);
    (tail.len() < behind.len() || behind.is_empty()).then_some((name, tail))
}

fn closed(node: &str) -> bool {
    if !node.starts_with(['"', '\'', '{', '[']) {
        return true;
    }
    let (mut depth, mut quote) = (0_usize, None);
    let (mut plain, mut before) = (false, ' ');
    let mut rest = node.chars().peekable();
    while let Some(c) = rest.next() {
        match (quote, c) {
            (Some('"'), '\\') => drop(rest.next()),
            (Some('\''), '\'') if rest.peek() == Some(&'\'') => drop(rest.next()),
            (Some(open), _) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '#') if !plain || matches!(before, ' ' | '\t') => return false,
            (None, '"' | '\'') if !plain => quote = Some(c),
            (None, '!' | '&') if !plain => {
                while rest.next_if(|&c| !" \t,[]{}".contains(c)).is_some() {}
            }
            (None, '{' | '[') => (depth, plain) = (depth + 1, false),
            (None, '}' | ']') => (depth, plain) = (depth.saturating_sub(1), false),
            (None, ',') => plain = false,
            (None, ':') if !plain || rest.peek().is_none_or(|&c| " \t,[]{}".contains(c)) => {
                plain = false;
            }
            (None, ' ' | '\t') => {}
            (None, _) => plain = true,
        }
        before = c;
        if quote.is_none() && depth == 0 {
            return true;
        }
    }
    false
}

fn value(node: &str) -> Option<&str> {
    let node = unpropertied(node);
    let from = match node.chars().next()? {
        '{' | '[' => return None,
        '"' | '\'' => {
            (1..=node.len()).find(|&end| node.is_char_boundary(end) && closed(&node[..end]))?
        }
        _ => 0,
    };
    let rest = &node[from..];
    let blank = |tail: &str| tail.is_empty() || tail.starts_with([' ', '\t']);
    let (at, _) = rest
        .match_indices(':')
        .find(|(at, _)| blank(&rest[at + 1..]))?;
    (uncommented(&rest[..at]).len() == at).then(|| rest[at + 1..].trim_start_matches([' ', '\t']))
}

fn unclosed<'a>(lines: &[&'a str]) -> Option<&'a str> {
    let mut block: Option<usize> = None;
    for line in lines {
        let (indent, rest) = split(line);
        if block.is_some_and(|parent| rest.is_empty() || indent > parent) {
            continue;
        }
        block = None;
        if bare(rest) {
            continue;
        }
        let mut node = rest;
        let mut parent = indent;
        let marked = |node: &'a str| {
            let behind = node.strip_prefix(['-', '?', ':'])?;
            (behind.is_empty() || behind.starts_with(' ')).then(|| behind.trim_start_matches(' '))
        };
        while let Some(behind) = marked(node) {
            parent = indent + rest.len() - node.len();
            node = behind;
        }
        if let Some(tail) = value(node) {
            parent = indent + rest.len() - node.len();
            node = tail;
        }
        let node = unpropertied(node);
        let scalar = node.strip_prefix(['|', '>']).is_some_and(|header| {
            let header =
                header.trim_start_matches(|c: char| c.is_ascii_digit() || "+-".contains(c));
            open(header.trim_start_matches([' ', '\t']))
        });
        if scalar {
            block = Some(parent);
        } else if !closed(node) {
            return Some(rest);
        }
    }
    None
}

fn named(tail: &str) -> Option<String> {
    let behind = |rest: &str| open(rest.trim_start_matches([' ', '\t']));
    match tail.chars().next() {
        Some('"') => {
            let (name, rest) = tail[1..].split_once('"')?;
            (!name.contains('\\') && behind(rest)).then(|| name.to_owned())
        }
        Some('\'') => {
            let mut name = String::new();
            let mut rest = tail[1..].chars();
            loop {
                match rest.next()? {
                    '\'' if rest.clone().next() == Some('\'') => {
                        rest.next();
                        name.push('\'');
                    }
                    '\'' => break,
                    c => name.push(c),
                }
            }
            behind(rest.as_str()).then_some(name)
        }
        Some(mark) if INDICATORS.contains(&mark) || "|>".contains(mark) => None,
        _ => Some(uncommented(tail).trim_end_matches([' ', '\t']).to_owned()),
    }
}

fn first(lines: &[&str], from: usize, end: usize) -> Option<(usize, usize)> {
    (from..end).find_map(|index| {
        let (indent, rest) = split(lines[index]);
        (!bare(rest)).then_some((index, indent))
    })
}

/// `run_values` reads the `run` values of the steps of each job of the workflow `text`.
///
/// `run_values` splits `text` at line feeds and uses indentation to match `steps` directly under a
/// job in `jobs` and `run` directly under a step.
pub fn run_values(text: &str) -> Vec<RunValue> {
    walked(text).values
}

#[derive(Default)]
struct Walk {
    values: Vec<RunValue>,
    steps: Vec<(String, String)>,
}

fn walked(text: &str) -> Walk {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut walk = Walk::default();
    let read = match unclosed(&lines) {
        Some(line) => Err((line.to_owned(), OPEN_VALUE)),
        None => workflow(&lines, &mut walk),
    };
    if let Err((text, refusal)) = read {
        walk.values.push(RunValue {
            job: String::new(),
            step: String::new(),
            text,
            refusal: Some(refusal),
        });
    }
    walk
}

struct Entry<'a> {
    line: usize,
    name: &'a str,
    tail: &'a str,
    end: usize,
}

type Unplaced = (String, &'static str);

fn entries<'a>(
    lines: &[&'a str],
    from: usize,
    column: usize,
    head: Option<&'a str>,
) -> Result<(Vec<Entry<'a>>, usize), Unplaced> {
    let mut found = Vec::new();
    let mut index = from;
    while index < lines.len() {
        let (indent, rest) = match head.filter(|_| index == from) {
            Some(head) => (column, head),
            None => split(lines[index]),
        };
        if bare(rest) {
            index += 1;
            continue;
        }
        if indent < column {
            break;
        }
        let Some((name, tail)) = key(rest).filter(|_| indent == column) else {
            return Err((rest.to_owned(), UNKEYED));
        };
        let mut end = index + 1;
        while end < lines.len() {
            let (deeper, text) = split(lines[end]);
            if !(bare(text)
                || deeper > column
                || (deeper == column && open(tail) && item(text).is_some()))
            {
                break;
            }
            end += 1;
        }
        found.push(Entry {
            line: index,
            name,
            tail,
            end,
        });
        index = end;
    }
    Ok((found, index))
}

fn mapping_below<'a>(
    lines: &[&'a str],
    entry: &Entry<'a>,
) -> Result<Option<Vec<Entry<'a>>>, Unplaced> {
    let Some((start, column)) = first(lines, entry.line + 1, entry.end) else {
        return Ok(None);
    };
    let (found, stop) = entries(lines, start, column, None)?;
    if stop < entry.end {
        return Err((split(lines[stop]).1.to_owned(), UNKEYED));
    }
    Ok(Some(found))
}

fn default_shell(lines: &[&str], keys: &[Entry<'_>]) -> Result<(), Unplaced> {
    for defaults in keys.iter().filter(|entry| entry.name == "defaults") {
        if !open(defaults.tail) {
            return Err((defaults.tail.to_owned(), DEFAULT_SHELL));
        }
        let below = mapping_below(lines, defaults)?.unwrap_or_default();
        for run in below.iter().filter(|entry| entry.name == "run") {
            if !open(run.tail) {
                return Err((run.tail.to_owned(), DEFAULT_SHELL));
            }
            let below = mapping_below(lines, run)?.unwrap_or_default();
            if let Some(shell) = below.iter().find(|entry| entry.name == "shell") {
                return Err((format!("shell: {}", shell.tail), DEFAULT_SHELL));
            }
        }
    }
    Ok(())
}

fn workflow(lines: &[&str], walk: &mut Walk) -> Result<(), Unplaced> {
    let start = first(lines, 0, lines.len()).map_or(0, |(index, _)| {
        let marker = lines[index].strip_prefix("---").filter(|tail| {
            tail.is_empty()
                || (tail.starts_with([' ', '\t']) && open(tail.trim_start_matches([' ', '\t'])))
        });
        index + usize::from(marker.is_some())
    });
    let (top, _) = entries(lines, start, 0, None)?;
    default_shell(lines, &top)?;
    for jobs in top.iter().filter(|entry| entry.name == "jobs") {
        if !open(jobs.tail) {
            return Err((jobs.tail.to_owned(), OTHER_JOBS));
        }
        let Some(each) = mapping_below(lines, jobs)? else {
            continue;
        };
        for job in &each {
            if !open(job.tail) {
                return Err((job.tail.to_owned(), OTHER_JOBS));
            }
            let Some(keys) = mapping_below(lines, job)? else {
                continue;
            };
            default_shell(lines, &keys)?;
            for steps in keys.iter().filter(|entry| entry.name == "steps") {
                if !open(steps.tail) {
                    return Err((steps.tail.to_owned(), OTHER_STEPS));
                }
                sequence(lines, steps, job.name, walk)?;
            }
        }
    }
    Ok(())
}

fn sequence(lines: &[&str], steps: &Entry<'_>, job: &str, walk: &mut Walk) -> Result<(), Unplaced> {
    let Some((start, dash)) = first(lines, steps.line + 1, steps.end) else {
        return Ok(());
    };
    let mut index = start;
    while index < steps.end {
        let (indent, rest) = split(lines[index]);
        let Some(behind) = item(rest).filter(|_| indent == dash) else {
            let refusal = if index == start { STEPS_BELOW } else { UNKEYED };
            return Err((rest.to_owned(), refusal));
        };
        let mut end = index + 1;
        while end < steps.end {
            let (deeper, text) = split(lines[end]);
            if !(bare(text) || deeper > dash) {
                break;
            }
            end += 1;
        }
        let at = dash + rest.len() - behind.len();
        step(lines, (index, end), at, behind, job, walk)?;
        index = end;
    }
    Ok(())
}

fn step(
    lines: &[&str],
    (index, end): (usize, usize),
    at: usize,
    behind: &str,
    job: &str,
    walk: &mut Walk,
) -> Result<(), Unplaced> {
    let (from, column, head) = if open(unpropertied(behind)) {
        let Some((from, column)) = first(lines, index + 1, end) else {
            return Err((behind.to_owned(), UNKEYED));
        };
        (from, column, None)
    } else {
        (index, at, Some(behind))
    };
    let node = unpropertied(head.unwrap_or_else(|| split(lines[from]).1));
    if node.starts_with(['{', '[', '*']) {
        return Err((node.to_owned(), FLOW_STEP));
    }
    let (keys, stop) = entries(lines, from, column, head)?;
    if stop < end {
        return Err((split(lines[stop]).1.to_owned(), UNKEYED));
    }
    if let Some(shell) = keys.iter().find(|entry| entry.name == "shell") {
        return Err((format!("shell: {}", shell.tail), SHELL));
    }
    let name = match keys.iter().find(|entry| entry.name == "name") {
        None => String::new(),
        Some(entry) => named(entry.tail)
            .filter(|_| first(lines, entry.line + 1, entry.end).is_none())
            .ok_or_else(|| (format!("name: {}", entry.tail), NAMED))?,
    };
    let name = name.as_str();
    walk.steps.push((job.to_owned(), name.to_owned()));
    for run in keys.iter().filter(|entry| entry.name == "run") {
        walk.values.push(run_value(
            &lines[run.line + 1..run.end],
            column,
            run.tail,
            name,
            job,
        )?);
    }
    Ok(())
}

fn run_value(
    range: &[&str],
    column: usize,
    value: &str,
    step: &str,
    job: &str,
) -> Result<RunValue, Unplaced> {
    let shallow = |line: &str| spaces(line) <= column;
    let noted = |line: &str| shallow(line) && split(line).1.starts_with('#');
    let outside = |line: &str| line.chars().any(|c| !c.is_ascii() && is_python_space(c));
    let edged = range.iter().any(|line| !noted(line) && outside(line));
    let mut body: Vec<&str> = range.to_vec();
    while body
        .last()
        .is_some_and(|line| strip_str(line).is_empty() || noted(line))
    {
        body.pop();
    }
    if let Some(line) = body
        .iter()
        .find(|line| shallow(line) && !strip_str(line).is_empty())
    {
        if !noted(line) {
            return Err((split(line).1.to_owned(), UNKEYED));
        }
        let words: Vec<&str> = body
            .iter()
            .filter(|line| !noted(line))
            .map(|line| strip_str(line))
            .filter(|word| !word.is_empty())
            .collect();
        return Err((words.join(" "), BEHIND_COMMENT));
    }
    let words: Vec<&str> = body.iter().map(|line| strip_str(line)).collect();
    let style = value
        .chars()
        .next()
        .filter(|first| matches!(first, '|' | '>'));
    let marked = value.starts_with(INDICATORS)
        || ["-", "?", ":"].iter().any(|mark| {
            value
                .strip_prefix(mark)
                .is_some_and(|behind| behind.is_empty() || behind.starts_with([' ', '\t']))
        });
    let value = match style {
        None if !marked => uncommented(value).trim_end_matches([' ', '\t']),
        None => value.trim_end_matches([' ', '\t']),
        Some(_) => value,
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
    let first = body.first().map_or(0, |line| spaces(line));
    let refusal = if style.is_none() && !body.is_empty() {
        Some(CONTINUED)
    } else if style.is_none() && marked {
        Some(MARKED)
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
    } else if outside(value) || edged {
        Some("a line of the run value holds white space outside ASCII")
    } else {
        None
    };
    Ok(RunValue {
        job: job.to_owned(),
        step: step.to_owned(),
        text,
        refusal,
    })
}

fn uncommented(value: &str) -> &str {
    value
        .match_indices('#')
        .find(|(at, _)| value[..*at].ends_with([' ', '\t']))
        .map_or(value, |(at, _)| &value[..at])
}

/// `spaces` counts the ASCII spaces that open `line`.
fn spaces(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

#[cfg(target_os = "linux")]
pub(crate) fn receipt_credit(job: &str) -> String {
    credit(&read(WORKFLOW), job)
}

#[cfg(target_os = "linux")]
pub(crate) fn credit(text: &str, job: &str) -> String {
    const CREDIT: &str = "Obligation receipt and credit";
    if let Some(character) = foreign(text) {
        panic!(
            "{WORKFLOW} holds U+{:04X}, which the run reader refuses",
            u32::from(character)
        );
    }
    let walk = walked(text);
    if let Some(unplaced) = walk.values.iter().find(|value| value.job.is_empty()) {
        panic!("{WORKFLOW}: {:?}: {}", unplaced.refusal, unplaced.text);
    }
    let named = walk
        .steps
        .iter()
        .filter(|(stands, name)| stands == job && name == CREDIT)
        .count();
    assert_eq!(named, 1, "{job} has one credit step");
    let other = |value: &&RunValue| value.job == job && value.step != CREDIT;
    if let Some(unread) = walk.values.iter().filter(other).find(|value| value.hides()) {
        panic!(
            "{job} holds a run value the reader cannot read in the step {:?}: {}",
            unread.step, unread.text
        );
    }
    let verifier = |value: &&RunValue| value.text.contains("verify-receipts");
    if let Some(beside) = walk.values.iter().filter(other).find(verifier) {
        panic!(
            "{job} names the verifier in the step {:?}, which is no credit step",
            beside.step
        );
    }
    let [value]: [&RunValue; 1] = walk
        .values
        .iter()
        .filter(|value| value.job == job && value.step == CREDIT)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap_or_else(|_| panic!("{job} has one credit step with one run command"));
    let command = value
        .command()
        .unwrap_or_else(|refusal| panic!("{job}'s credit step: {refusal}: {}", value.text));
    assert!(!command.is_empty(), "{job}'s credit step runs no command");
    command.to_owned()
}

pub fn lane_calls(text: &str) -> impl Iterator<Item = &str> {
    static LANE: LazyLock<Regex> =
        LazyLock::new(|| compiled(&format!(r"scripts/rust-lane\.sh[ \t]+({NAME}+)")));
    LANE.captures_iter(text)
        .map(|found| found.get(1).expect("the pattern has one group").as_str())
}

fn unread_mention(text: &str) -> Option<&str> {
    const FILE: &str = "rust-lane.sh";
    let ends = |c: char| c.is_ascii_whitespace() || ";&|()<>".contains(c);
    let plain = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    text.match_indices(FILE).find_map(|(at, _)| {
        let behind = &text[at + FILE.len()..];
        let word = behind.trim_start_matches([' ', '\t']);
        let word = &word[..word.find(ends).unwrap_or(word.len())];
        let ahead = text[..at].strip_suffix("scripts/");
        let called = behind.is_empty() || behind.starts_with(ends);
        if ahead.is_some() && called && word.chars().all(plain) {
            return None;
        }
        let line = &text[ahead.map_or(at, str::len)..];
        Some(&line[..line.find('\n').unwrap_or(line.len())])
    })
}

#[derive(Clone, Copy)]
enum Place<'a> {
    Any,
    Job(&'a str),
    Own,
}

pub fn lane_commands(text: &str) -> Result<Keyed, String> {
    commands(&[text], Place::Any)
}

pub fn job_lane_commands(text: &str, job: &str) -> Result<Keyed, String> {
    commands(&[text], Place::Job(job))
}

pub fn own_lane_commands(texts: &[&str]) -> Result<Keyed, String> {
    commands(texts, Place::Own)
}

#[track_caller]
pub fn checkout_lane_commands() -> Keyed {
    match own_lane_commands(&[&read(WORKFLOW), &read(HARDWARE_WORKFLOW)]) {
        Ok(commands) => commands,
        Err(refusal) => panic!("the workflows' lane steps: {refusal}"),
    }
}

fn commands(texts: &[&str], place: Place<'_>) -> Result<Keyed, String> {
    let mut commands = Keyed::default();
    for value in texts.iter().flat_map(|text| run_values(text)) {
        if let Some(refusal) = value.refusal.filter(|refusal| UNPLACED.contains(refusal)) {
            return Err(format!(
                "a step the run reader cannot place, {refusal}: {}",
                value.text
            ));
        }
        if matches!(place, Place::Job(job) if job != value.job) {
            continue;
        }
        let mut calls = lane_calls(&value.text);
        let lane = calls.next().filter(|lane| LANES.contains(lane));
        if let Some(refusal) = value
            .refusal
            .filter(|refusal| lane.is_none() && OPAQUE.contains(refusal))
        {
            return Err(format!(
                "a run value the reader cannot read, {refusal}: {}",
                value.text
            ));
        }
        if let Some(behind) = calls.find(|call| LANES.contains(call)) {
            return Err(format!(
                "a run value calls the lane {behind} behind its first call"
            ));
        }
        let unread = unread_mention(&value.text);
        if let Some(mention) = unread.filter(|_| lane.is_none() || value.refusal.is_none()) {
            return Err(format!(
                "a run value names the lane script in a form the reader cannot read: {mention}"
            ));
        }
        let Some(lane) = lane else {
            continue;
        };
        if matches!(place, Place::Own) && value.job != runner(lane) {
            return Err(format!(
                "the lane {lane} starts in the job {}, where the job {} runs it",
                value.job,
                runner(lane)
            ));
        }
        let command = value
            .command()
            .map_err(|refusal| format!("the step of the lane {lane}: {refusal}"))?;
        if commands.find(lane).is_some() {
            return Err(format!("two run values start the lane {lane}"));
        }
        commands.insert(lane.to_owned(), command.to_owned());
    }
    if let Some(character) = texts.iter().find_map(|text| foreign(text)) {
        return Err(format!(
            "the workflow holds U+{:04X}, a character the run reader refuses",
            u32::from(character)
        ));
    }
    Ok(commands)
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
            let value = if value.starts_with(['"', '\'']) {
                value
            } else {
                uncommented(value)
            };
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
