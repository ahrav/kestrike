//! The module derives read roles, effects, gate states, escalation parameters, parameter names and
//! `aws` profiles from a runbook's text. The module reads the committed runbook index and the files
//! its entries name.
//!
//! Lines, visible lines, headings, code spans, README citations and tags come from
//! `kestrike_tools::readiness`. White space is Python's `str` white space ([`words`], [`strip_str`]),
//! and a word character is a letter, a number or `_` ([`is_word`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use kestrike_tools::classes::{compiled, is_word};
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::readiness as rd;
use kestrike_tools::text::{self, Text, strip_str, words};
use regex::Regex;

pub(crate) static HEADER_ROW: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"(?m)^\| (Status|Highest effect and overlays|Entry conditions|Entry points) \| (.*) \|$",
    )
});
static STEP_EFFECT: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A- \*\*Effect(?::\*\*|\*\*:) (.+)\z"));
pub(crate) static NAMED_ID: LazyLock<Regex> = LazyLock::new(|| compiled(r"`([a-z0-9][a-z0-9-]*)`"));
static ACCESS_ROW: LazyLock<Regex> = LazyLock::new(|| compiled(r"(?m)^\| Required access \|.*$"));
static PARENT: LazyLock<Regex> = LazyLock::new(|| compiled(r"As \[(RB-[a-z-]+)\]"));
static LINK_MARK: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A\(README\.md#([^)]+)\)\z"));
static ESCALATION: LazyLock<Regex> = LazyLock::new(|| compiled(r"\{escalation_[a-z_]+\}"));
static ESCALATION_ROW: LazyLock<Regex> = LazyLock::new(|| row_of("Escalation"));
static PARAMETER: LazyLock<Regex> = LazyLock::new(|| compiled(r"\{([a-z][a-z0-9_]*\*?)\}"));
const PARAMETERS_HEADING: &str = "## Parameters";
static LINK_TARGET: LazyLock<Regex> = LazyLock::new(|| compiled(r"\]\([^)]*\)"));
static SPAN_TEXT: LazyLock<Regex> = LazyLock::new(|| compiled(r"`([^`]*)`"));
static CALL: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A[a-z][a-z0-9-]*\z"));

/// A read role with the groups of marks by which a text makes the read (`makes`).
type Reads = &'static [(&'static str, &'static [&'static [&'static str]])];

const STATUS_READ: &[&str] = &[
    "`status.json`",
    "(README.md#reading-the-reconciler-status)",
    "{state_dir}",
];
const REPORT_READ: &[&str] = &["(README.md#reading-a-host-report)"];
const DIRECTORY_EDIT: &[&str] = &[
    "(README.md#editing-the-directory-file)",
    "the operator hold with [RB-zone-hold]",
];
const EC2_READ: &[&str] = &["aws ec2 ", "{ec2_read_profile}"];
const GUIDE_READS: Reads = &[
    (
        "{store_read_role}",
        &[&[
            "(README.md#reading-a-store-record)",
            "shard record's standby",
        ]],
    ),
    ("{report_viewer}", &[REPORT_READ]),
    ("{state_dir}", &[STATUS_READ]),
    ("{ec2_read_role}", &[EC2_READ]),
];
const STEP_READS: Reads = &[
    ("{ec2_read_role}", &[EC2_READ]),
    (
        "{store_read_role}",
        &[&[
            "aws dynamodb ",
            "(README.md#reading-a-store-record)",
            "shard-record read",
            "read every shard record",
        ]],
    ),
    ("{directory_file}", &[&["{directory_file}"], DIRECTORY_EDIT]),
    ("{directory_lock}", &[&["{directory_lock}"], DIRECTORY_EDIT]),
    ("{state_dir}", &[STATUS_READ]),
    ("{origin_rate_source}", &[&["{origin_rate_source}"]]),
    ("{report_viewer}", &[REPORT_READ]),
];
/// [`step_reads_undeclared`] removes this sentence before it looks for a read of the status.
pub(crate) const NO_STATUS_READ: &str = "The shard rows of `status.json` are no such list";
/// The states `gate.state` prints.
pub(crate) const GATE_STATES: &[&str] =
    &["Idle", "Admitting", "Verifying", "Held", "Halted", "Done"];
/// The state the sealed field prints beside the lowercase [`GATE_STATES`].
pub(crate) const SEALED_ONLY: &[&str] = &["absent"];
const STATE_FIELD: &str = "gate.state";
const SEALED: &str = "zones.";
/// The profile that opens each command of a service, as two words.
const PROFILES: &[(&str, &str)] = &[
    ("ec2", "--profile {ec2_read_profile}"),
    ("dynamodb", "--profile {store_read_profile}"),
];

/// `short_spans` writes each code span of `text` as one backtick, its content stripped of white
/// space at both ends with each inner backtick written as `'`, and one backtick.
fn short_spans(text: &str) -> String {
    let (mut short, mut from) = (String::with_capacity(text.len()), 0);
    for span in rd::spans(text) {
        let found = &text[span.clone()];
        let run = found.bytes().take_while(|&byte| byte == b'`').count();
        short.push_str(&text[from..span.start]);
        short.push('`');
        short.push_str(&strip_str(&found[run..found.len() - run]).replace('`', "'"));
        short.push('`');
        from = span.end;
    }
    short.push_str(&text[from..]);
    short
}

/// When `rest` starts with `` `zones.gate.state` `` or `` `gate.state` ``, `field_at` returns the
/// prefix (`SEALED` or `""`) and the byte length of the whole match, both backticks included.
fn field_at(rest: &str) -> Option<(&'static str, usize)> {
    let inner = rest.strip_prefix('`')?;
    let (sealed, inner) = inner
        .strip_prefix(SEALED)
        .map_or(("", inner), |after| (SEALED, after));
    inner.strip_prefix(STATE_FIELD)?.strip_prefix('`')?;
    Some((sealed, sealed.len() + STATE_FIELD.len() + 2))
}

/// `state_fields` pairs each field's prefix (`SEALED` or `""`) with the text that follows the field,
/// left to right. That text ends where `sentence_end` ends it.
fn state_fields(text: &str) -> Vec<(&'static str, &str)> {
    let (mut found, mut at) = (Vec::new(), 0);
    while let Some(tick) = text[at..].find('`').map(|offset| at + offset) {
        let Some((sealed, length)) = field_at(&text[tick..]) else {
            at = tick + 1;
            continue;
        };
        let end = sentence_end(text, tick + length);
        found.push((sealed, &text[tick + length..end]));
        at = end;
    }
    found
}

/// The end of the sentence that starts at byte `from` of `text`: before the first `.` outside a code
/// span, before a code span that is itself a field, before a backtick with no later backtick, or at
/// the end of `text`.
fn sentence_end(text: &str, from: usize) -> usize {
    let mut end = from;
    loop {
        match text[end..].chars().next() {
            Some('`') if field_at(&text[end..]).is_none() => match text[end + 1..].find('`') {
                Some(close) => end += close + 2,
                None => return end,
            },
            Some(other) if other != '`' && other != '.' => end += other.len_utf8(),
            _ => return end,
        }
    }
}

/// `forms` maps each lowercase state that the field of prefix `sealed` reads to the spelling the
/// field prints, or to `None` for a state whose every spelling is a finding behind that field.
fn forms(sealed: &str) -> BTreeMap<String, Option<String>> {
    let lower = GATE_STATES.iter().map(|name| (name.to_lowercase(), *name));
    if sealed.is_empty() {
        lower
            .map(|(lower, name)| (lower, Some(name.to_owned())))
            .chain(SEALED_ONLY.iter().map(|name| ((*name).to_owned(), None)))
            .collect()
    } else {
        lower
            .map(|(lower, _)| lower)
            .chain(SEALED_ONLY.iter().map(|name| name.to_lowercase()))
            .map(|lower| (lower.clone(), Some(lower)))
            .collect()
    }
}

/// `gate_text` returns `text` as the gate-state rule reads it: each run of white space as one blank,
/// each code span between single backticks with its inner backticks as `'`, and each link without
/// its destination.
fn gate_text(text: &str) -> String {
    let short = short_spans(&blanked(text));
    LINK_TARGET.replace_all(&short, "]").into_owned()
}

/// Whether [`miswritten_gate_states`] reads a state field in `text`.
pub(crate) fn reads_a_state_field(text: &str) -> bool {
    !state_fields(&gate_text(text)).is_empty()
}

pub(crate) fn miswritten_gate_states(text: &str) -> Vec<(String, String)> {
    let read = gate_text(text);
    let (plain, sealed_forms) = (forms(""), forms(SEALED));
    let mut found = Vec::new();
    for (sealed, sentence) in state_fields(&read) {
        let forms = if sealed.is_empty() {
            &plain
        } else {
            &sealed_forms
        };
        for span in SPAN_TEXT.captures_iter(sentence) {
            let value = span.get(1).map_or("", |value| value.as_str());
            if value.ends_with("status.json") {
                continue;
            }
            match forms.get(&value.to_lowercase()) {
                None => break,
                Some(form) if form.as_deref() != Some(value) => {
                    found.push((format!("{sealed}{STATE_FIELD}"), value.to_owned()));
                }
                Some(_) => {}
            }
        }
    }
    found
}

fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or_default()
}

fn access_row(text: &str) -> Result<&str, String> {
    ACCESS_ROW
        .find(text)
        .map(|row| row.as_str())
        .ok_or_else(|| {
            format!(
                "no Required access row in the text that opens {:?}",
                first_line(text)
            )
        })
}

/// `files` maps an index id to the repository path of its file, and `texts` maps a path to its text.
/// The result is `""` where the Required access row of `text` holds no match of `PARENT`, whose id
/// is `RB-` and lowercase letters and hyphens.
pub(crate) fn inherited_access<'a>(
    text: &str,
    texts: &'a BTreeMap<String, String>,
    files: &BTreeMap<String, String>,
) -> Result<&'a str, String> {
    let Some(parent) = PARENT.captures(access_row(text)?) else {
        return Ok("");
    };
    let id = &parent[1];
    let file = files
        .get(id)
        .ok_or_else(|| format!("the Required access row names {id}, which the index lacks"))?;
    let parent = texts
        .get(file)
        .ok_or_else(|| format!("{file}, the file of {id}, is unread"))?;
    access_row(parent).map_err(|missing| format!("{file}: {missing}"))
}

/// `makes` also matches a mark `(README.md#<anchor>)` when `cited` contains `<anchor>`.
fn makes(mark: &str, text: &str, cited: &BTreeSet<String>) -> bool {
    text.contains(mark)
        || LINK_MARK
            .captures(mark)
            .is_some_and(|link| cited.contains(&link[1]))
}

fn blanked(text: &str) -> String {
    words(text).collect::<Vec<_>>().join(" ")
}

/// `roles` returns, in `reads` order, each role that `text` matches a mark of.
fn roles(reads: Reads, text: &str, cited: &BTreeSet<String>) -> Vec<&'static str> {
    reads
        .iter()
        .filter(|(_, marks)| {
            marks
                .iter()
                .flat_map(|group| group.iter())
                .any(|mark| makes(mark, text, cited))
        })
        .map(|(role, _)| *role)
        .collect()
}

fn cited(text: &str) -> Result<BTreeSet<String>, String> {
    rd::cited_anchors(text).map_err(|refusal| refusal.to_string())
}

pub(crate) fn undeclared(text: &str) -> Result<Vec<&'static str>, String> {
    let read = blanked(text);
    let mut made = roles(GUIDE_READS, &read, &cited(&read)?);
    if !made.is_empty() {
        let declared = access_row(text)?;
        made.retain(|role| !declared.contains(role));
    }
    Ok(made)
}

/// `lines` holds `rd::lines(text)`, `shown` indexes `rd::visible(text)` by line number, and `titles`
/// holds the line numbers of the shown headings. `steps` pairs each step heading's line number with
/// the exclusive end of its section, which is `lines.len()` for a section that reaches the end.
struct Steps<'a> {
    lines: Vec<&'a str>,
    shown: BTreeMap<usize, &'a str>,
    titles: BTreeSet<usize>,
    steps: Vec<(usize, usize)>,
}

/// `opens_step` accepts the text behind a heading's `#` run when at least one space or tab precedes
/// `Step` and `Step` ends the text or precedes a character outside [`is_word`].
fn opens_step(words: &str) -> bool {
    let rest = words.trim_start_matches([' ', '\t']);
    rest.len() < words.len()
        && rest
            .strip_prefix("Step")
            .is_some_and(|after| !after.chars().next().is_some_and(is_word))
}

/// A step opens at a shown level-three heading whose text `opens_step` accepts and ends at the next
/// shown heading of level one to three, or behind the last line.
fn steps_of(text: &str) -> Steps<'_> {
    let lines = rd::lines(text);
    let shown: BTreeMap<usize, &str> = rd::visible(text).into_iter().collect();
    let headings: Vec<(usize, u8, &str)> = shown
        .iter()
        .filter_map(|(&at, &line)| rd::heading(line).map(|(end, level)| (at, level, &line[end..])))
        .collect();
    let steps = headings
        .iter()
        .enumerate()
        .filter(|&(_, &(_, level, words))| level == 3 && opens_step(words))
        .map(|(place, &(at, _, _))| {
            let end = headings[place + 1..]
                .iter()
                .find(|&&(_, level, _)| level <= 3);
            (at, end.map_or(lines.len(), |&(later, _, _)| later))
        })
        .collect();
    let titles = headings.iter().map(|&(at, _, _)| at).collect();
    Steps {
        lines,
        shown,
        titles,
        steps,
    }
}

/// `not_read_only` lists each step whose Effect fields on its shown lines differ from the one value
/// `READ-ONLY`, by its stripped heading line, then under `elsewhere` each value other than
/// `READ-ONLY` of a field on any other line, including block contents. A text with no step opens the
/// list with `("### Step", [])`.
pub(crate) fn not_read_only(text: &str) -> Vec<(String, Vec<String>)> {
    let Steps {
        lines,
        shown,
        steps,
        ..
    } = steps_of(text);
    let fields: BTreeMap<usize, &str> = lines
        .iter()
        .enumerate()
        .filter_map(|(at, line)| {
            let found = STEP_EFFECT.captures(line)?;
            Some((at, found.get(1)?.as_str()))
        })
        .collect();
    let stepped: Vec<(usize, Vec<usize>)> = steps
        .iter()
        .map(|&(start, end)| {
            let held =
                (start + 1..end).filter(|at| shown.contains_key(at) && fields.contains_key(at));
            (start, held.collect())
        })
        .collect();
    let own: BTreeSet<usize> = stepped
        .iter()
        .flat_map(|(_, held)| held.iter().copied())
        .collect();
    let other: Vec<String> = fields
        .iter()
        .filter(|&(at, value)| !own.contains(at) && *value != "READ-ONLY")
        .map(|(_, value)| (*value).to_owned())
        .collect();
    let mut found = Vec::new();
    if steps.is_empty() {
        found.push(("### Step".to_owned(), Vec::new()));
    }
    for (start, held) in stepped {
        let values: Vec<String> = held.iter().map(|at| fields[at].to_owned()).collect();
        if values != ["READ-ONLY"] {
            found.push((strip_str(lines[start]).to_owned(), values));
        }
    }
    if !other.is_empty() {
        found.push(("elsewhere".to_owned(), other));
    }
    found
}

/// `step_reads_undeclared` returns `["### Step"]` where no step holds a shown line, other than a
/// heading, with text left by `rd::untagged` and `strip_str`. Otherwise it reads the text from the
/// first step's heading onward, including block contents. It removes backslash and line feed pairs,
/// collapses white space runs to one blank, removes `NO_STATUS_READ`, and returns the roles of
/// `STEP_READS` whose marks match the read text and whose names neither the Required access row nor
/// `inherited` contains.
pub(crate) fn step_reads_undeclared(
    text: &str,
    inherited: &str,
) -> Result<Vec<&'static str>, String> {
    let Steps {
        lines,
        shown,
        titles,
        steps,
    } = steps_of(text);
    let bodied = steps.iter().any(|&(start, end)| {
        (start + 1..end).any(|at| {
            !titles.contains(&at)
                && shown
                    .get(&at)
                    .is_some_and(|line| !strip_str(&rd::untagged(line)).is_empty())
        })
    });
    let Some(&(first, _)) = steps.first().filter(|_| bodied) else {
        return Ok(vec!["### Step"]);
    };
    let joined = lines[first..].join("\n").replace("\\\n", "");
    let reads = blanked(&joined).replace(NO_STATUS_READ, "");
    let cited = cited(&reads)?;
    let declared = format!("{}{inherited}", access_row(text)?);
    let mut made = roles(STEP_READS, &reads, &cited);
    made.retain(|role| !declared.contains(role));
    Ok(made)
}

fn row_of(name: &str) -> Regex {
    compiled(&format!(r"(?m)^\| {} \| (.*) \|$", regex::escape(name)))
}

/// `row` is `row_of(name)`, and the result is the content cell of its first match in `text`.
fn header_row<'a>(text: &'a str, row: &Regex, name: &str) -> Result<&'a str, String> {
    row.captures(text)
        .and_then(|found| found.get(1))
        .map(|cell| cell.as_str())
        .ok_or_else(|| format!("no {name} row in the header"))
}

pub(crate) fn escalation_parameters(text: &str) -> BTreeSet<&str> {
    ESCALATION
        .find_iter(text)
        .map(|found| found.as_str())
        .collect()
}

/// The escalation parameters that `text` names and its Escalation row omits, sorted.
pub(crate) fn unescalated(text: &str) -> Result<Vec<String>, String> {
    let declared = escalation_parameters(header_row(text, &ESCALATION_ROW, "Escalation")?);
    Ok(escalation_parameters(text)
        .difference(&declared)
        .map(|name| (*name).to_owned())
        .collect())
}

/// `parameters` returns the name inside each parameter reference of `text`, such as `oncall` in
/// `{oncall}`. Names match `[a-z][a-z0-9_]*`, with an optional trailing `*` for a family. The scan
/// skips matches whose opening brace immediately follows `$` or `\u`.
pub(crate) fn parameters(text: &str) -> BTreeSet<&str> {
    PARAMETER
        .captures_iter(text)
        .filter_map(|found| {
            let before = &text[..found.get(0)?.start()];
            let named = !before.ends_with('$') && !before.ends_with("\\u");
            found.get(1).filter(|_| named).map(|name| name.as_str())
        })
        .collect()
}

/// `parameters_section` returns the lines of `readme` from its `## Parameters` line to the next
/// line that starts `## `, or to the end. It requires exactly one `## Parameters` line.
pub(crate) fn parameters_section(readme: &str) -> Result<&str, String> {
    let mut starts = Vec::new();
    let mut at = 0;
    for line in readme.split_inclusive('\n') {
        if line.trim_end_matches('\n') == PARAMETERS_HEADING {
            starts.push(at);
        }
        at += line.len();
    }
    let [start] = starts[..] else {
        return Err(format!(
            "{} lines read {PARAMETERS_HEADING:?} where one is expected",
            starts.len()
        ));
    };
    let body = &readme[start + PARAMETERS_HEADING.len()..];
    let end = body.find("\n## ").map_or(body.len(), |next| next + 1);
    Ok(&readme[start..start + PARAMETERS_HEADING.len() + end])
}

/// `unlisted` returns the sorted parameter names in `text` that need entries in the
/// `## Parameters` section of `readme`. The section lists a parameter by its own name or by a
/// family, a listed name that ends in `*` whose prefix the parameter starts with.
pub(crate) fn unlisted(readme: &str, text: &str) -> Result<Vec<String>, String> {
    let listed = parameters(parameters_section(readme)?);
    let families: Vec<&str> = listed
        .iter()
        .filter_map(|name| name.strip_suffix('*'))
        .collect();
    Ok(parameters(text)
        .into_iter()
        .filter(|name| {
            !listed.contains(name) && !families.iter().any(|family| name.starts_with(family))
        })
        .map(str::to_owned)
        .collect())
}

/// A command starts at `aws` that a blank, a tab, a line feed or the end of the text follows, and
/// that follows no word character, `=` or `,`: behind `=` or `,` the word ends an argument's value,
/// as in `Values=aws platform`.
fn starts_command(text: &str, at: usize) -> bool {
    text[at..]
        .strip_prefix("aws")
        .is_some_and(|after| matches!(after.chars().next(), None | Some(' ' | '\t' | '\n')))
        && !text[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c == '=' || c == ',' || is_word(c))
}

/// `commands` removes backslash and line feed pairs before scanning and returns one word vector per
/// `aws` command. It collects the words behind `aws` and the spaces or tabs that follow it, up to the
/// next command start (`starts_command`), line feed, backtick or the end of the text.
pub(crate) fn commands(text: &str) -> Vec<Vec<String>> {
    let text = text.replace("\\\n", "");
    let (mut found, mut at) = (Vec::new(), 0);
    while let Some(next) = text[at..].chars().next() {
        if !starts_command(&text, at) {
            at += next.len_utf8();
            continue;
        }
        let start = at + "aws".len();
        let mut end = start;
        while let Some(next) = text[end..].chars().next() {
            if next == '\n' || next == '`' || starts_command(&text, end) {
                break;
            }
            end += next.len_utf8();
        }
        found.push(words(&text[start..end]).map(str::to_owned).collect());
        at = end;
    }
    found
}

/// Whether `words` open with a service of `PROFILES`, a subcommand of lowercase letters, digits and
/// hyphens that starts with a letter, and the two words of that service's profile.
fn opens_with_its_profile(words: &[String]) -> bool {
    let word = |at: usize| words.get(at).map_or("", String::as_str);
    PROFILES.iter().any(|&(service, profile)| {
        service == word(0)
            && CALL.is_match(word(1))
            && words
                .iter()
                .skip(2)
                .take(2)
                .map(String::as_str)
                .eq(text::words(profile))
    })
}

/// `unprofiled` returns, as `aws` and its words joined by blanks, each command of `commands` that
/// opens with another form than `opens_with_its_profile` accepts.
pub(crate) fn unprofiled(text: &str) -> Vec<String> {
    commands(text)
        .into_iter()
        .filter(|words| !opens_with_its_profile(words))
        .map(|words| {
            ["aws".to_owned()]
                .into_iter()
                .chain(words)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

pub(crate) fn owned(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

pub(crate) fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(field, value)| ((*field).to_owned(), (*value).to_owned()))
        .collect()
}

pub(crate) fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `text_at` reads the file at `path` as UTF-8 and converts `\r\n` and `\r` to `\n`.
pub(crate) fn text_at(path: &Path) -> String {
    let text =
        fs::read_to_string(path).unwrap_or_else(|error| panic!("{path:?} reads as UTF-8: {error}"));
    text::newlines(text)
}

/// `committed` reads the repository file `path` as [`text_at`] does, through the path that
/// `Path::components` gives for `path`: repeated separators, a trailing `/` and each `.` past the
/// first component drop out, and each `..` stays.
pub(crate) fn committed(path: &str) -> String {
    let normal: PathBuf = Path::new(path).components().collect();
    let text = fs::read_to_string(root().join(normal))
        .unwrap_or_else(|error| panic!("{path} reads as UTF-8: {error}"));
    text::newlines(text)
}

/// `markdown_files` returns the path of each entry of `directory` whose name ends in the bytes
/// `.md`, in the code point order of the names that `Text::from_os` decodes.
pub(crate) fn markdown_files(directory: &Path) -> Vec<PathBuf> {
    let listed =
        fs::read_dir(directory).unwrap_or_else(|error| panic!("{directory:?} lists: {error}"));
    let mut names: Vec<PathBuf> = listed
        .map(|entry| {
            entry
                .unwrap_or_else(|error| panic!("{directory:?} lists: {error}"))
                .file_name()
        })
        .filter(|name| name.as_bytes().ends_with(b".md"))
        .map(|name| directory.join(name))
        .collect();
    names.sort_by_cached_key(|path| Text::from_os(path.as_os_str()));
    names
}

pub(crate) fn document(path: &str) -> Value {
    json::parse_unique(&committed(path)).unwrap_or_else(|error| panic!("{path} parses: {error}"))
}

pub(crate) fn member<'a>(value: &'a Value, key: &str, holder: &str) -> &'a Value {
    match value {
        Value::Object(object) => object.get(key),
        _ => None,
    }
    .unwrap_or_else(|| panic!("{holder}: no member {key:?} in {value:?}"))
}

pub(crate) fn string<'a>(value: &'a Value, holder: &str) -> &'a str {
    match value {
        Value::String(text) => text.to_str(),
        _ => None,
    }
    .unwrap_or_else(|| panic!("{holder}: {value:?} is no string"))
}

pub(crate) fn array<'a>(value: &'a Value, holder: &str) -> &'a [Value] {
    match value {
        Value::Array(items) => items,
        _ => panic!("{holder}: {value:?} is no array"),
    }
}

/// The path of the runbook index from the tree's top, which [`entries`] reads.
pub(crate) fn index_path() -> String {
    format!("{}index.json", rd::RUNBOOKS)
}

pub(crate) fn entries() -> Vec<Object> {
    let path = index_path();
    let holder = format!("{path}: \"entries\"");
    array(member(&document(&path), "entries", &path), &holder)
        .iter()
        .map(|entry| match entry {
            Value::Object(object) => object.clone(),
            _ => panic!("{holder}: the entry {entry:?} is no object"),
        })
        .collect()
}

pub(crate) fn field<'a>(entry: &'a Object, key: &str) -> &'a str {
    let holder = format!("{}: {key:?}", index_path());
    let value = entry
        .get(key)
        .unwrap_or_else(|| panic!("{holder}: an entry has none"));
    string(value, &holder)
}

/// `indexed_files` maps each `id` to the `file` of its last index entry.
pub(crate) fn indexed_files() -> BTreeMap<String, String> {
    entries()
        .iter()
        .map(|entry| {
            (
                field(entry, "id").to_owned(),
                field(entry, "file").to_owned(),
            )
        })
        .collect()
}

/// `guides` yields the `file` of each entry of `entries` whose `kind` is `investigation`, in the
/// order of `entries`.
pub(crate) fn guides(entries: &[Object]) -> impl Iterator<Item = &str> {
    entries
        .iter()
        .filter(|entry| field(entry, "kind") == "investigation")
        .map(|entry| field(entry, "file"))
}

pub(crate) fn indexed_runbooks(files: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let files: BTreeSet<&String> = files.values().collect();
    files
        .into_iter()
        .map(|file| (file.clone(), committed(file)))
        .collect()
}
