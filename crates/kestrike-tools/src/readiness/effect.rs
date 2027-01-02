//! The module uses a runbook's highest effect and the procedure files a guide reaches for an alarm to
//! identify which runbook index entries need a live rung and explain why.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use super::citations::{BLOCK, COLUMNS, PADDING, cells};
use super::{
    Block, CLOSED, DESTINATION, RUNBOOKS, UNSHOWN, bare, decoded, inset, is_slug, lines, unescape,
    unled, unlinked, unspanned, visible, walk,
};
use crate::classes;
use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::text::{Text, text};
use crate::tools::scan_document_figures::marks;

macro_rules! effect {
    () => {
        "Highest effect and overlays"
    };
}

pub const EFFECT: &str = effect!();

pub const HEADER: [&str; 2] = ["| Row | Content |", "| --- | --- |"];
const HEADER_CELLS: [&str; 2] = ["Row", "Content"];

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
        r"\A(?:\| ",
        effect!(),
        r" \| (?:READ-ONLY|REVERSIBLE)",
        r"(?:[ ,;()][A-Za-z0-9 ,;()\-]*)? \|)\z",
    ))
});
static RISKY: LazyLock<Regex> = LazyLock::new(|| classes::compiled(&risky()));
static ANCHOR: LazyLock<Regex> = LazyLock::new(|| classes::compiled(CLOSED));
static LINE_END: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"\r\n?|\n"));
static INLINE: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\[[^\[\]\\`<>&]*\]\([A-Za-z0-9._/#\-]*\)"));
static MARKUP: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!("<!--.*?-->|{TAGGED}")));
static UNCLOSED: LazyLock<Regex> = LazyLock::new(|| classes::compiled(TAGGED));
/// `HTML_OPENS` matches, behind at most three spaces, a line that opens an HTML block: `<!--`,
/// `<![CDATA[`, `<!` ahead of an ASCII letter, `<?`, a listed tag name behind `<` or `</` and ahead
/// of a space, a tab, `>`, `/>` or the line's end, and a tag of any name with no attribute that
/// stands alone on its line. A name is read in either case of its ASCII letters alone: U+017F is no
/// `s` of one and U+212A no `k`.
static HTML_OPENS: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(concat!(
        r"(?i-u)\A {0,3}<(?:!(?:--|\[CDATA\[|[a-z])|\?",
        r"|/?(?:address|article|aside|base|basefont|blockquote|body|caption|center|col|colgroup",
        r"|dd|details|dialog|dir|div|dl|dt|fieldset|figcaption|figure|footer|form|frame|frameset",
        r"|h[1-6]|head|header|hr|html|iframe|legend|li|link|main|menu|menuitem|nav|noframes|ol",
        r"|optgroup|option|p|param|pre|script|search|section|style|summary|table|tbody|td",
        r"|textarea|tfoot|th|thead|title|tr|track|ul)(?:[ \t>]|/>|\z)",
        r"|/?[a-z][a-z0-9-]*[ \t]*/?>[ \t]*\z)",
    ))
});

/// `MARKUP` and `UNCLOSED` match a tag of one line or one of the marks `*`, `_`, `~` and the backtick
/// through `TAGGED`.
const TAGGED: &str = r"<[^<>\n]*>|[*_~`]";
static OTHER: LazyLock<Regex> = LazyLock::new(|| classes::compiled(&other()));
static ODD: LazyLock<Regex> = LazyLock::new(|| classes::compiled(&format!("<|{}", other())));

/// `OTHER` matches the link syntax that sends [`plainly`] to its reading of each line: a `][`, a `![`,
/// and a `](` whose destination reaches a delimiter or the end of the text before its closing `)`.
fn other() -> String {
    format!(r#"\]\[|!\[|\]\({DESTINATION}(?:[\s\x1c-\x1f(<>"'\\%&]|\z)"#)
}

const BLANK: &str = r"[\s\x1c-\x1f&&[^\r\n]]";

/// The words `irreversible` and `high blast radius`, each letter in any case. Between two letters of a
/// word stand zero or more matches of [`UNSHOWN`]; between two words stand zero or more white space
/// characters other than a carriage return and a line feed, characters from U+001C to U+001F, hyphens,
/// line ends with the quote markers that open the next line, matches of [`UNSHOWN`] and closed anchors.
fn risky() -> String {
    let within = format!("(?:{UNSHOWN})*");
    let between = format!(r"(?:{BLANK}|-|[\r\n](?:[ \t]*>)*|{UNSHOWN}|{CLOSED})*");
    let word = |word: &str| {
        word.chars()
            .map(String::from)
            .collect::<Vec<_>>()
            .join(&within)
    };
    let phrase = |words: &[&str]| {
        words
            .iter()
            .map(|one| word(one))
            .collect::<Vec<_>>()
            .join(&between)
    };
    folded(&format!(
        "{}|{}",
        phrase(&["irreversible"]),
        phrase(&["high", "blast", "radius"])
    ))
}

/// `folded` matches `pattern` in any letter case and reads each `i` of `pattern` as a class of `i`,
/// U+0130 and U+0131, which a case-insensitive Python 3.9.25 pattern matches for `i`. Every `i` of
/// `pattern` stands as a literal letter, outside an escape and a class.
fn folded(pattern: &str) -> String {
    format!("(?i:{})", pattern.replace('i', r"[i\x{130}\x{131}]"))
}

/// The highest effect a runbook's text states, as [`stated_effect`] reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Risky,
    Mild,
    /// A header table that states a mild effect over a text that [`plainly`] rejects.
    Marked,
}

/// `settled` returns `content` with each line end as one line feed and then each closed anchor
/// ([`CLOSED`]) as one space, both read on the text as written. The anchor's pattern is read in the
/// case it is written in, so an anchor in capitals stays standing.
fn settled(content: &str) -> String {
    let ended = LINE_END.replace_all(content, "\n");
    ANCHOR.replace_all(&ended, " ").into_owned()
}

/// `judged` returns `content` with no line that is a mark of a figure by [`marks`]. Such a line names how the
/// figure below it came about, and a page shows nothing of it. Where `numbered` is true a blank line stands in
/// its place, so every line keeps its number. Where it is false the line goes, so a header below a mark stands
/// on the third line, where its readers look for it. Every other comment stays.
pub(super) fn judged(content: &str, numbered: bool) -> Cow<'_, str> {
    let taken = marks(content);
    if taken.is_empty() {
        return content.into();
    }
    let lines = content.split_inclusive('\n').enumerate();
    lines
        .map(|(at, line)| match taken.contains(&at) {
            true if numbered => &line[line.trim_end_matches(['\r', '\n']).len()..],
            true => "",
            false => line,
        })
        .collect()
}

/// `stated_effect` reads the [`judged`] form of `content`.
///
/// It returns `Risky` when `RISKY` matches `content`, its [`decoded`] form, or the
/// [`decoded`] form of [`settled`]. The page reads a closed anchor and a line end as written and the
/// name beside them decoded, and [`decoded`] reads neither as the page does: it turns a percent escape
/// in the anchor's `id` into a character that closes no anchor, drops a backslash there and a tab
/// inside the tag, and drops a carriage return that ends a line alone. Otherwise
/// it returns `None` unless the first line starts with `# ` and holds no `<`, the second line is empty,
/// the third and fourth lines are [`HEADER`], and the lines from the fifth up to the next empty line
/// match `HEADER_ROW` whole with the names of [`HEADER_ROWS`] in order, the [`EFFECT`] row also
/// matching `MILD_ROW` whole. For such a header it returns `Mild` when [`plainly`] returns true and
/// `Marked` when it returns false.
///
/// # Errors
///
/// `stated_effect` returns the fault of [`decoded`] and of [`plainly`]; [`decoded`] runs only when
/// `RISKY` misses `content`, and on [`settled`] only when it also misses the decoded form.
pub fn stated_effect(content: &str) -> Result<Option<Effect>, Refusal> {
    let content = &*judged(content, false);
    if RISKY.is_match(content)
        || RISKY.is_match(&decoded(content, false)?)
        || RISKY.is_match(&decoded(&settled(content), false)?)
    {
        return Ok(Some(Effect::Risky));
    }
    let lines = lines(content);
    let Some(rows) = header_rows(&lines).filter(|_| !lines[0].contains('<')) else {
        return Ok(None);
    };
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

/// `header_rows` returns the lines of `lines` from the fifth up to the next empty line where the
/// first line starts with `# `, the second is empty and the third and fourth are [`HEADER`].
fn header_rows<'l, 'c>(lines: &'l [&'c str]) -> Option<&'l [&'c str]> {
    if !(lines[0].starts_with("# ") && lines.get(1..4) == Some(&["", HEADER[0], HEADER[1]][..])) {
        return None;
    }
    let rows = &lines[4..];
    Some(
        &rows[..rows
            .iter()
            .position(|line| line.is_empty())
            .unwrap_or(rows.len())],
    )
}

fn row_cells(line: &str) -> Vec<&str> {
    let pad = [' ', '\t', '\x0b', '\x0c'];
    let line = line.trim_start_matches([' ', '\t']).trim_end_matches(pad);
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut cells = Vec::new();
    let mut from = 0;
    for (at, _) in line.match_indices('|') {
        if !line[..at].ends_with('\\') {
            cells.push(line[from..at].trim_matches(pad));
            from = at + 1;
        }
    }
    if from < line.len() || cells.is_empty() {
        cells.push(line[from..].trim_matches(pad));
    }
    cells
}

/// `is_blank` holds for a line of spaces and tabs alone.
pub fn is_blank(line: &str) -> bool {
    line.trim_matches([' ', '\t']).is_empty()
}

/// `stated_status` returns the cells of the row `Status` of the header table of `content`, as
/// [`header_cells`] reads them. The table opens at the third line, where the first line starts with
/// `# ` and the second is blank.
pub fn stated_status(content: &str) -> Vec<&str> {
    let mut lines = walk(content);
    let titled = lines.next().is_some_and(|line| line.1.starts_with("# "))
        && lines.next().is_some_and(|line| is_blank(line.1));
    if titled {
        header_cells(lines, "Status")
    } else {
        Vec::new()
    }
}

/// `header_cells` returns the second cell of each row whose first cell is `name`, in row order, of
/// the header table that `lines`, lines as [`walk`] gives them, open with. The page fills a row of
/// one cell with an empty second one, so such a row gives the empty text. The table opens where
/// the first line's cells are `Row` and `Content`, and the second line holds two delimiter cells:
/// hyphens with an optional colon on either side. Neither of the two has an assigned block or matches
/// `BLOCK`, as a line behind four blanks does. The table body ends before the first line that has an
/// assigned block or matches `BLOCK`, that holds more than `COLUMNS` cells, or above which the rows
/// leave more than `PADDING` of the table's cells empty. `header_cells` takes no line of `lines`
/// behind that one.
pub fn header_cells<'c>(
    lines: impl Iterator<Item = (usize, &'c str, Option<Block>)>,
    name: &str,
) -> Vec<&'c str> {
    let tagged = |line: &str| {
        let rest = line.trim_start_matches(' ');
        line.len() - rest.len() <= 3 && rest.starts_with('<')
    };
    let ends = |line: &str| BLOCK.is_match(line) && (!tagged(line) || HTML_OPENS.is_match(line));
    let ruled = |cell: &str| {
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        !cell.is_empty() && cell.bytes().all(|byte| byte == b'-')
    };
    let mut rows = lines
        .take_while(|(_, line, block)| block.is_none() && !ends(line))
        .map(|(_, line, _)| line);
    let opens = rows
        .next()
        .is_some_and(|line| row_cells(line) == HEADER_CELLS)
        && rows.next().is_some_and(
            |line| matches!(row_cells(line)[..], [left, right] if ruled(left) && ruled(right)),
        );
    if !opens {
        return Vec::new();
    }
    let mut padding = 0;
    rows.take_while(|line| {
        let width = cells(line);
        let held = width <= COLUMNS && padding <= PADDING;
        padding += HEADER_CELLS.len().saturating_sub(width);
        held
    })
    .filter_map(|line| match row_cells(line)[..] {
        [first, ref rest @ ..] if first == name => Some(rest.first().copied().unwrap_or_default()),
        _ => None,
    })
    .collect()
}

/// `lines` holds the lines of `content` in order. `plainly` returns false when `content` holds a
/// character outside ASCII, holds `&` and [`unescape`] yields a character outside ASCII, holds `<!--`,
/// or holds three backticks or three tildes and [`inset`] matches a line of `lines`. Otherwise it
/// returns true when `content` holds no `<` and `OTHER` misses it. Otherwise it returns whether
/// [`bare`] accepts the [`unspanned`] text of every line that `ODD` matches, among the [`visible`]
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

/// `plain` decodes `text` and removes each comment from `<!--` to `-->` and each tag from `<` to `>`
/// within one line, and each mark `*`, `_`, `~` and backtick.
///
/// # Errors
///
/// `plain` returns the fault of [`decoded`].
pub fn plain(text: &str) -> Result<String, Refusal> {
    Ok(unmarked(&decoded(text, false)?))
}

/// `unmarked` removes every match of `MARKUP` from `decoded`. Each match lies within one line, and a
/// comment match ends at a `-->`, so `MARKUP` scans each line up to its last `-->` and `UNCLOSED`,
/// which holds tags and marks alone, scans the rest of the line.
fn unmarked(decoded: &str) -> String {
    let mut found = String::with_capacity(decoded.len());
    for line in decoded.split_inclusive('\n') {
        let cut = line.rfind("-->").map_or(0, |at| at + 3);
        MARKUP
            .split(&line[..cut])
            .chain(UNCLOSED.split(&line[cut..]))
            .for_each(|part| found.push_str(part));
    }
    found
}

/// `shown` is the [`decoded`] form of `text` with each plain link's destination removed by
/// [`unlinked`].
///
/// # Errors
///
/// `shown` returns the fault of [`decoded`].
pub fn shown(text: &str) -> Result<String, Refusal> {
    decoded(&unlinked(text), false)
}

/// `readings` returns the three forms of `text` that the searches of [`routed`] read, in the order
/// of [`Readings`].
///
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

/// `routed` reads the [`judged`] form of `content`.
///
/// It returns all of `files` when [`plainly`] returns false for `content` or [`is_slug`] rejects
/// `alarm`. Otherwise it selects each line one of whose [`readings`] holds `alarm` as a whole run of
/// ASCII letters, digits, `_` and `-`. If a selected line still holds `[` or `]` once every link
/// `[text](destination)` of `INLINE` is removed, `routed` searches the [`readings`] of all of
/// `content`; otherwise it searches the selected lines' readings. Each of `files` is a path that
/// starts with [`RUNBOOKS`]: its name is the rest behind as many code points as [`RUNBOOKS`] holds,
/// whatever they are. `routed` returns each file whose name stands in a searched form at a start,
/// overlapping starts included, where the character ahead is absent or other than an ASCII letter, a
/// digit, `_`, `-` and `.`, and the first character behind the run of `.` that follows the name is
/// absent or other than an ASCII letter, a digit, `_`, `-` and `/`.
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
    let content = &*judged(content, true);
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

/// `holds_name` applies the name rule of [`routed`] to `form` and `name`. `past` is the end of the run
/// of `.` behind the furthest match end; a later match that ends inside that run reuses `past` as the
/// place of the character behind it.
fn holds_name(form: &str, name: &str) -> bool {
    let mut past = 0;
    let mut from = 0;
    while let Some(found) = form[from..].find(name) {
        let at = from + found;
        let end = at + name.len();
        if end >= past {
            past = end + form[end..].bytes().take_while(|&byte| byte == b'.').count();
        }
        let ahead = form[..at].chars().next_back();
        let behind = form[past..].chars().next();
        if !ahead.is_some_and(|character| slugged(character) || character == '.')
            && !behind.is_some_and(|character| slugged(character) || character == '/')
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
    "its header, stating no READ-ONLY or REVERSIBLE effect in the row `",
    effect!(),
    "` of the table under its title, asks of it",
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
    stated: &BTreeMap<&'v Text, (&'v str, Option<Effect>)>,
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
    let found = match member(entry, at, "file")? {
        Value::String(file) => stated.get_key_value(file),
        _ => None,
    };
    let Some((&file, &(content, effect))) = found else {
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
        effect,
    })
}

fn paged<'r>(alarm: &Text, row: &'r Value) -> Result<Option<&'r Text>, Refusal> {
    let fault = |what: &str| Refusal::fault(text!("alarm row ", alarm, " ", what));
    let Value::Object(row) = row else {
        return Err(fault("is no object"));
    };
    let severity = row
        .get("severity")
        .ok_or_else(|| fault("holds no severity"))?;
    if !is(severity, "page") {
        return Ok(None);
    }
    match row.get("runbook") {
        None => Err(fault("holds no runbook")),
        Some(Value::Array(_) | Value::Object(_)) => {
            Err(fault("names its runbook by a list or an object"))
        }
        Some(Value::String(runbook)) => Ok(Some(runbook)),
        Some(Value::Integer(_) | Value::Float(_) | Value::Bool(_) | Value::Null) => Ok(None),
    }
}

/// `live_rungs` maps each entry id that needs a live rung to its first reason, in this order: each
/// entry whose file's [`stated_effect`] is `Risky`; then, for each alarm of `alarms` in the order of
/// its id whose `severity` is `page` and whose `runbook` is an entry's id, that entry, and where that
/// entry's `kind` is `investigation`, each `procedure` entry of each file [`routed`] returns for the
/// entry's text and the alarm, files in order; then, in one walk of the entries in their order, each
/// entry whose file's effect is `None` or `Marked`. Where two entries bear one id, the later one is
/// the alarm's entry. Each `procedure` entry's `file` is a path that starts with [`RUNBOOKS`], as
/// [`routed`] reads its files.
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
    let stated = texts
        .iter()
        .map(|(path, content)| Ok((path, (content.as_str(), stated_effect(content)?))))
        .collect::<Result<BTreeMap<_, _>, Refusal>>()?;
    let read = entries
        .iter()
        .enumerate()
        .map(|(at, entry)| indexed(at, entry, &stated))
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
    let mut by_id: BTreeMap<&Text, &Entry<'_>> = BTreeMap::new();
    for entry in &read {
        by_id.insert(entry.id, entry);
    }
    let mut procedures: BTreeMap<&Text, Vec<&Text>> = BTreeMap::new();
    for entry in read.iter().filter(|entry| is(entry.kind, "procedure")) {
        procedures.entry(entry.file).or_default().push(entry.id);
    }
    let mut rows: Vec<&(Text, Value)> =
        alarms.map(|rows| rows.iter().collect()).unwrap_or_default();
    rows.sort_by(|one, other| one.0.cmp(&other.0));
    for (alarm, row) in rows {
        let Some(runbook) = paged(alarm, row)? else {
            continue;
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
        let reached = routed(guide.content, alarm, procedures.keys().copied())?;
        for file in &reached {
            // `routed` returns a subset of the files it is given, the keys of `procedures`.
            for slug in &procedures[file] {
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
            Some(Effect::Risky | Effect::Mild) => continue,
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
