//! The module uses a runbook's highest effect and the procedure files a guide reaches for an alarm to
//! identify which runbook index entries need a live rung and explain why.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use super::{
    CLOSED, DESTINATION, RUNBOOKS, UNSHOWN, bare, decoded, inset, is_slug, lines, unescape, unled,
    unlinked, unspanned, visible,
};
use crate::classes;
use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::text::{Text, text};

pub const EFFECT: &str = "Highest effect and overlays";

pub const HEADER: [&str; 2] = ["| Row | Content |", "| --- | --- |"];

pub const HEADER_ROWS: [&str; 15] = [
    "Owner",
    "Revision",
    "Status",
    "Outcome",
    "Applies to / excludes",
    "Entry conditions",
    "Global abort",
    "Required access",
    "Decision authority",
    EFFECT,
    "Execution ownership",
    "Verification",
    "Escalation",
    "Entry points",
    "Evidence",
];

static HEADER_ROW: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\A(?:\| ([A-Za-z][A-Za-z /]*) \|[^<]*)\z"));
static MILD_ROW: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(concat!(
        r"\A(?:\| Highest effect and overlays \| (?:READ-ONLY|REVERSIBLE)",
        r"(?:[ ,;()][A-Za-z0-9 ,;()\-]*)? \|)\z",
    ))
});
static RISKY: LazyLock<Regex> = LazyLock::new(|| classes::compiled(&risky()));
static INLINE: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\[[^\[\]\\`<>&]*\]\([A-Za-z0-9._/#\-]*\)"));
static MARKUP: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"<!--.*?-->|<[^<>\n]*>|[*_~`]"));
static OTHER: LazyLock<Regex> = LazyLock::new(|| classes::compiled(&other()));
static ODD: LazyLock<Regex> = LazyLock::new(|| classes::compiled(&format!("<|{}", other())));

fn other() -> String {
    format!(r#"\]\[|!\[|\]\({DESTINATION}(?:[\s\x1c-\x1f(<>"'\\%&]|\z)"#)
}

/// The words `irreversible` and `high blast radius`, each letter in any case. Between two letters of a
/// word stand zero or more matches of [`UNSHOWN`]; between two words stand zero or more white space
/// characters other than a carriage return and a line feed, hyphens, line ends with the quote markers
/// that open the next line, matches of [`UNSHOWN`] and closed anchors.
fn risky() -> String {
    let within = format!("(?:{UNSHOWN})*");
    let between = format!(r"(?:[\s\x1c-\x1f&&[^\r\n]]|-|[\r\n](?:[ \t]*>)*|{UNSHOWN}|{CLOSED})*");
    let classes = [&["irreversible"][..], &["high", "blast", "radius"]].map(|words| {
        words
            .iter()
            .map(|word| {
                word.chars()
                    .map(String::from)
                    .collect::<Vec<_>>()
                    .join(&within)
            })
            .collect::<Vec<_>>()
            .join(&between)
    });
    cased(&classes.join("|"))
}

/// `cased` expands each ASCII letter of `pattern` outside an escape into a class: its two ASCII cases,
/// with U+0130 and U+0131 beside `i`, U+212A beside `k` and U+017F beside `s`, the code points a
/// case-insensitive Python 3.9.25 pattern matches for that letter. An escape is a backslash and the
/// character behind it, and `\x` takes up to two further characters.
fn cased(pattern: &str) -> String {
    let mut written = String::with_capacity(pattern.len() * 4);
    let mut rest = pattern.chars();
    while let Some(character) = rest.next() {
        match character {
            '\\' => {
                written.push(character);
                let escaped = rest.next();
                written.extend(escaped);
                if escaped == Some('x') {
                    written.extend(rest.by_ref().take(2));
                }
            }
            'A'..='Z' | 'a'..='z' => {
                let lower = character.to_ascii_lowercase();
                let extra = match lower {
                    'i' => r"\x{130}\x{131}",
                    'k' => r"\x{212a}",
                    's' => r"\x{17f}",
                    _ => "",
                };
                written.push_str(&format!("[{lower}{}{extra}]", lower.to_ascii_uppercase()));
            }
            other => written.push(other),
        }
    }
    written
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Risky,
    Mild,
    /// A header table that states a mild effect over a text that [`plainly`] rejects.
    Marked,
}

/// `stated_effect` returns `Risky` when [`RISKY`] matches `content` or its [`decoded`] form. Otherwise
/// it returns `None` unless the first line starts with `# ` and holds no `<`, the second line is empty,
/// the third and fourth lines are [`HEADER`], and the lines from the fifth up to the next empty line
/// match [`HEADER_ROW`] whole with the names of [`HEADER_ROWS`] in order, the [`EFFECT`] row also
/// matching [`MILD_ROW`] whole. For such a header it returns `Mild` when [`plainly`] returns true and
/// `Marked` when it returns false.
///
/// # Errors
///
/// `stated_effect` returns the fault of [`decoded`] and of [`plainly`]; [`decoded`] runs only when
/// [`RISKY`] misses `content`.
pub fn stated_effect(content: &str) -> Result<Option<Effect>, Refusal> {
    if RISKY.is_match(content) || RISKY.is_match(&decoded(content, false)?) {
        return Ok(Some(Effect::Risky));
    }
    let lines = lines(content);
    if !(lines[0].starts_with("# ")
        && !lines[0].contains('<')
        && lines.get(1..4) == Some(&["", HEADER[0], HEADER[1]][..]))
    {
        return Ok(None);
    }
    let rest = &lines[4..];
    let rows = &rest[..rest
        .iter()
        .position(|line| line.is_empty())
        .unwrap_or(rest.len())];
    let held = rows.len() == HEADER_ROWS.len()
        && rows.iter().zip(HEADER_ROWS).all(|(row, name)| {
            HEADER_ROW
                .captures(row)
                .is_some_and(|found| &found[1] == name)
                && (name != EFFECT || MILD_ROW.is_match(row))
        });
    if !held {
        return Ok(None);
    }
    Ok(Some(if plainly(content, &lines)? {
        Effect::Mild
    } else {
        Effect::Marked
    }))
}

/// `lines` holds the lines of `content` in order. `plainly` returns false when `content` holds a
/// character outside ASCII, holds `&` and [`unescape`] yields a character outside ASCII, holds `<!--`,
/// or holds three backticks or three tildes and [`inset`] matches a line of `lines`. Otherwise it
/// returns true when `content` holds no `<` and [`OTHER`] misses it. Otherwise it returns whether
/// [`bare`] accepts the [`unspanned`] text of every line that [`ODD`] matches, among the [`visible`]
/// lines when `content` holds three backticks or three tildes and among all of `lines` otherwise.
///
/// # Errors
///
/// `plainly` returns the fault of [`unescape`], which runs only on an ASCII `content` that holds `&`.
pub fn plainly(content: &str, lines: &[&str]) -> Result<bool, Refusal> {
    let fenced = content.contains("```") || content.contains("~~~");
    if !content.is_ascii()
        || content.contains('&') && !unescape(content)?.is_ascii()
        || content.contains("<!--")
        || fenced && lines.iter().any(|line| inset(line))
    {
        return Ok(false);
    }
    if !content.contains('<') && !OTHER.is_match(content) {
        return Ok(true);
    }
    let shown: Vec<(usize, &str)> = if fenced {
        visible(content)
    } else {
        lines.iter().copied().enumerate().collect()
    };
    let rest = unspanned(shown.iter().copied());
    Ok(shown
        .iter()
        .filter(|(_, line)| ODD.is_match(line))
        .all(|(at, _)| matches!(rest.get(at), Some(Some(text)) if bare(text))))
}

/// `Readings` stores the [`decoded`], [`plain`] and [`shown`] forms of one text in that order.
pub type Readings = [String; 3];

/// `plain` is the [`decoded`] form of `text` with every match of [`MARKUP`] removed.
///
/// # Errors
///
/// `plain` returns the fault of [`decoded`].
pub fn plain(text: &str) -> Result<String, Refusal> {
    Ok(unmarked(&decoded(text, false)?))
}

fn unmarked(decoded: &str) -> String {
    MARKUP.replace_all(decoded, "").into_owned()
}

/// # Errors
///
/// `shown` returns the fault of [`decoded`].
pub fn shown(text: &str) -> Result<String, Refusal> {
    decoded(&unlinked(text), false)
}

/// # Errors
///
/// `readings` returns the fault of [`decoded`], which reads `text` itself ahead of its [`unlinked`]
/// form.
pub fn readings(text: &str) -> Result<Readings, Refusal> {
    let whole = decoded(text, false)?;
    let plain = unmarked(&whole);
    Ok([whole, plain, shown(text)?])
}

/// `read_lines` returns the [`lines`] of `content`, the [`readings`] of each line (of [`unled`] line
/// where the line holds `<`), and [`plainly`] over `content` and those lines.
///
/// # Errors
///
/// `read_lines` returns the fault of [`readings`], computed for every line ahead of [`plainly`], and
/// the fault of [`plainly`].
pub fn read_lines(content: &str) -> Result<(Vec<&str>, Vec<Readings>, bool), Refusal> {
    let lines = lines(content);
    let read = lines
        .iter()
        .map(|line| {
            if line.contains('<') {
                readings(&unled(line))
            } else {
                readings(line)
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let plain = plainly(content, &lines)?;
    Ok((lines, read, plain))
}

/// `routed` returns all of `files` when [`plainly`] returns false for `content` or [`is_slug`] rejects
/// `alarm`. Otherwise it selects each line with a form of its [`readings`] for which [`holds_id`]
/// returns true for `alarm`. If a selected line still holds `[` or `]` once every match of [`INLINE`]
/// is removed, `routed` searches the [`readings`] of all of `content`; otherwise it searches the
/// selected lines' readings. It returns each file for which [`holds_name`] returns true in a searched
/// form for the name that [`named`] gives.
///
/// # Errors
///
/// `routed` returns the fault of [`read_lines`], which reads every line ahead of either test, and of
/// [`readings`] over all of `content`.
pub fn routed<'f>(
    content: &str,
    alarm: &Text,
    files: impl IntoIterator<Item = &'f Text>,
) -> Result<BTreeSet<Text>, Refusal> {
    let (lines, read, plain) = read_lines(content)?;
    let Some(id) = alarm.to_str().filter(|_| plain && is_slug(alarm)) else {
        return Ok(files.into_iter().cloned().collect());
    };
    let own: Vec<usize> = (0..read.len())
        .filter(|&at| read[at].iter().any(|form| holds_id(form, id)))
        .collect();
    let whole;
    let reach: Vec<&Readings> = if own
        .iter()
        .any(|&at| INLINE.replace_all(lines[at], "").contains(['[', ']']))
    {
        whole = readings(content)?;
        vec![&whole]
    } else {
        own.iter().map(|&at| &read[at]).collect()
    };
    Ok(files
        .into_iter()
        .filter(|file| {
            named(file).is_some_and(|name| {
                reach
                    .iter()
                    .flat_map(|forms| forms.iter())
                    .any(|form| holds_name(form, name))
            })
        })
        .cloned()
        .collect())
}

fn slugged(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_' || character == '-'
}

/// `holds_id` returns true when `id` equals a field of `form` delimited by characters other than ASCII
/// letters, digits, `_` and `-`.
fn holds_id(form: &str, id: &str) -> bool {
    form.split(|character| !slugged(character))
        .any(|run| run == id)
}

/// `named` skips as many code points of `file` as [`RUNBOOKS`] holds and returns the rest, or `None`
/// when the rest holds a surrogate.
fn named(file: &Text) -> Option<&str> {
    let bytes = file.as_bytes();
    let at = (0..bytes.len())
        .filter(|&at| bytes[at] & 0xc0 != 0x80)
        .nth(RUNBOOKS.chars().count())
        .unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[at..]).ok()
}

fn holds_name(form: &str, name: &str) -> bool {
    let mut dotted: Vec<usize> = Vec::new();
    let mut from = 0;
    while let Some(found) = form[from..].find(name) {
        let at = from + found;
        if dotted.is_empty() {
            dotted = vec![form.len(); form.len() + 1];
            for offset in (0..form.len()).rev() {
                if form.as_bytes()[offset] == b'.' {
                    dotted[offset] = dotted[offset + 1];
                } else {
                    dotted[offset] = offset;
                }
            }
        }
        let ahead = form[..at].chars().next_back();
        let behind = form[dotted[at + name.len()]..].chars().next();
        if !ahead.is_some_and(|character| slugged(character) || character == '.')
            && !behind.is_some_and(|character| slugged(character) || matches!(character, '.' | '/'))
        {
            return true;
        }
        let Some(next) = form[at..].chars().next() else {
            return false;
        };
        from = at + next.len_utf8();
    }
    false
}

const RISKY_NEED: &str = "its IRREVERSIBLE or HIGH-BLAST-RADIUS step asks of it";

const UNSTATED_NEED: &str = concat!(
    "its header, stating no READ-ONLY or REVERSIBLE effect in the row `Highest effect and overlays` of ",
    "the table under its title, asks of it",
);

const MARKED_NEED: &str = concat!(
    "its text, holding what this check does not read in full (an HTML tag outside a code span, a ",
    "comment opener anywhere, a run of three backticks or tildes off the first column of a line, a ",
    "link other than `[text](destination)` with a plain destination, a `<` or such a link on a line ",
    "that keeps a backtick outside its code spans or opens one inside a link, a tag, a web address or ",
    "a footnote's label, or after such a line, up to the next blank line or fenced block, or a ",
    "character outside ASCII), asks of it",
);

/// `unlived` starts the sentence for runbook `name`, read as `status`, that lacks the isolated-live or
/// game-day rung.
pub fn unlived(name: &Text, status: &Text) -> Text {
    text!(
        "runbook ",
        name,
        " reads ",
        status,
        " without the isolated-live or game-day rung"
    )
}

struct Entry<'v> {
    id: &'v Text,
    file: &'v Text,
    kind: &'v Value,
    content: &'v str,
    effect: Option<Effect>,
}

fn is(value: &Value, word: &str) -> bool {
    matches!(value, Value::String(text) if *text == word)
}

fn member<'v>(entry: &'v Object, at: usize, name: &str) -> Result<&'v Value, Refusal> {
    entry
        .get(name)
        .ok_or_else(|| Refusal::fault(text!("runbook entry ", at, " holds no ", name)))
}

fn indexed<'v>(
    at: usize,
    entry: &'v Value,
    texts: &'v BTreeMap<Text, String>,
    effects: &BTreeMap<&Text, Option<Effect>>,
) -> Result<Entry<'v>, Refusal> {
    let Value::Object(entry) = entry else {
        return Err(Refusal::fault(text!("runbook entry ", at, " is no object")));
    };
    let Value::String(id) = member(entry, at, "id")? else {
        return Err(Refusal::fault(text!(
            "runbook entry ",
            at,
            " holds an id that is no text"
        )));
    };
    let read = match member(entry, at, "file")? {
        Value::String(file) => texts.get_key_value(file),
        _ => None,
    };
    let Some((file, content)) = read else {
        return Err(Refusal::fault(text!(
            "runbook entry ",
            id,
            " names a file whose text is not given"
        )));
    };
    Ok(Entry {
        id,
        file,
        kind: member(entry, at, "kind")?,
        content,
        effect: effects.get(file).copied().flatten(),
    })
}

/// `live_rungs` maps each entry id that needs a live rung to its first reason, in this order: each
/// entry whose file's [`stated_effect`] is `Risky`; then, for each alarm of `alarms` in the order of
/// its id whose `severity` is `page` and whose `runbook` is an entry's id, that entry, and where that
/// entry's `kind` is `investigation`, each `procedure` entry of each file [`routed`] returns for the
/// entry's text and the alarm, files in order; then each entry whose file's effect is `None` and each
/// whose effect is `Marked`. Where two entries bear one id, the later one is the alarm's entry.
///
/// # Errors
///
/// `live_rungs` returns the fault of [`stated_effect`] over each text of `texts` and of [`routed`], and
/// a fault for an entry that is no object, that lacks `id`, `file` or `kind`, whose `id` is no text or
/// whose `file` is no key of `texts`, and for an alarm row that is no object, that lacks `severity`, or
/// whose `severity` is `page` and whose `runbook` is absent, a list or an object.
pub fn live_rungs(
    entries: &[Value],
    texts: &BTreeMap<Text, String>,
    alarms: Option<&Object>,
) -> Result<BTreeMap<Text, Text>, Refusal> {
    let effects = texts
        .iter()
        .map(|(path, content)| Ok((path, stated_effect(content)?)))
        .collect::<Result<BTreeMap<_, _>, Refusal>>()?;
    let read = entries
        .iter()
        .enumerate()
        .map(|(at, entry)| indexed(at, entry, texts, &effects))
        .collect::<Result<Vec<_>, _>>()?;
    let mut needs = BTreeMap::new();
    for entry in read
        .iter()
        .filter(|entry| entry.effect == Some(Effect::Risky))
    {
        needs
            .entry(entry.id.clone())
            .or_insert_with(|| Text::from(RISKY_NEED));
    }
    let by_id: BTreeMap<&Text, &Entry<'_>> = read.iter().map(|entry| (entry.id, entry)).collect();
    let mut procedures: BTreeMap<&Text, Vec<&Text>> = BTreeMap::new();
    for entry in read.iter().filter(|entry| is(entry.kind, "procedure")) {
        procedures.entry(entry.file).or_default().push(entry.id);
    }
    let mut rows: Vec<&(Text, Value)> =
        alarms.map(|rows| rows.iter().collect()).unwrap_or_default();
    rows.sort_by(|one, other| one.0.cmp(&other.0));
    for (alarm, row) in rows {
        let fault = |what: &str| Refusal::fault(text!("alarm row ", alarm, " ", what));
        let Value::Object(row) = row else {
            return Err(fault("is no object"));
        };
        if !is(
            row.get("severity")
                .ok_or_else(|| fault("holds no severity"))?,
            "page",
        ) {
            continue;
        }
        let runbook = match row.get("runbook") {
            None => return Err(fault("holds no runbook")),
            Some(Value::Array(_) | Value::Object(_)) => {
                return Err(fault("names its runbook by a list or an object"));
            }
            Some(Value::String(runbook)) => runbook,
            Some(_) => continue,
        };
        let Some(guide) = by_id.get(runbook) else {
            continue;
        };
        needs
            .entry(runbook.clone())
            .or_insert_with(|| text!("paging alarm ", alarm, " asks of it"));
        if !is(guide.kind, "investigation") {
            continue;
        }
        for file in routed(guide.content, alarm, procedures.keys().copied())? {
            for slug in procedures.get(&file).into_iter().flatten() {
                needs.entry((*slug).clone()).or_insert_with(|| {
                    text!("paging alarm ", alarm, " asks of it through ", guide.id)
                });
            }
        }
    }
    for entry in &read {
        let need = match entry.effect {
            None => UNSTATED_NEED,
            Some(Effect::Marked) => MARKED_NEED,
            Some(_) => continue,
        };
        needs
            .entry(entry.id.clone())
            .or_insert_with(|| Text::from(need));
    }
    Ok(needs)
}

#[cfg(test)]
#[path = "effect_tests.rs"]
mod tests;
