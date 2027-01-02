//! This module parses runbook index bytes and checks each entry against its runbook file, the
//! production sources the runbook cites, the alarm catalog's links and the entry's rehearsal. A check
//! applies its rules in a fixed order and returns the first refusal; for a `STALE` entry it lists the
//! digest's reason before the actions' reasons.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::effect::judged;
use super::inputs;
use super::record::{keyed, listed, refused_index};
use super::sections::raised;
use super::{
    ACTION_KEYS, ENTRY_KEYS, INDEX, INPUT_LIMIT, README, REHEARSAL_KEYS, RESULTS, RUNBOOK_INDEX,
    RUNGS, STATUSES, Sections, Seen, VERIFIED, anchors, bound_sources, check_action, cited_anchors,
    cited_readings, cited_sections, dated, filled, lines, marks, need_index, rested_digest,
    runbook_file, runbook_slug, same_person, stated_status, unescape, unresolved,
};
use crate::classes;
use crate::hit_gate::Refusal;
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::{COMMIT, Sources, digest};
use crate::python;
use crate::recovery_packages;
use crate::text::{Text, text};

/// A step heading as the README's step contract writes it, `### Step N: <name>`: a heading of level
/// three whose text opens with `Step` and a label of letters, digits and hyphens that holds a
/// digit, as `1`, `G2`, `P-2` and the `4` of `4 (exit A)` are.
static STEP: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\A {0,3}###[ \t]+Step[ \t]+[A-Za-z-]*[0-9]"));
static STEPLIKE: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(
        r"(?:#{3,}[^\p{L}\p{N}]*|#{1,2}[^\p{L}\p{N}#][^\p{L}\p{N}]*)(?i:step)(?:\P{L}|\z)",
    )
});
static GUIDE: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\A(?:RB-route-[A-Za-z0-9][A-Za-z0-9_-]*\.md)\z"));

fn member<'e>(entry: &'e Object, key: &str) -> Result<&'e Value, Refusal> {
    entry
        .get(key)
        .ok_or_else(|| Refusal::fault(text!("the runbook index entry holds no ", key)))
}

fn among(value: &Value, items: &[&str]) -> bool {
    items
        .iter()
        .any(|item| python::same(value, &Value::String(Text::from(*item))))
}

/// `read_index` returns `(entries, sections)` from the index encoded in `data`, where `sections` lists
/// the README sections, and two empty lists where `data` is `None`.
///
/// # Errors
///
/// `read_index` propagates the refusals of [`recovery_packages::parse`] for the subject `runbook
/// index`. It returns a [`Refusal::refused`] under the runbook index where the index is not an object
/// of exactly the keys `index`, `version`, `sections` and `entries`, with the name of [`INDEX`], an
/// integer token equal to its version, and two lists.
pub fn read_index(data: Option<&[u8]>) -> Result<(Vec<Value>, Vec<Value>), Refusal> {
    let Some(data) = data else {
        return Ok((Vec::new(), Vec::new()));
    };
    let index = recovery_packages::parse(data, &Text::from(RUNBOOK_INDEX))?;
    let version = Value::Integer(Integer::from(INDEX.version));
    if let Value::Object(mut index) = index
        && keyed(&index, &["entries", "index", "sections", "version"])
        && matches!(index.get("index"), Some(Value::String(name)) if *name == INDEX.index)
        && index.get("version") == Some(&version)
        && let (Some(Value::Array(entries)), Some(Value::Array(sections))) =
            (index.remove("entries"), index.remove("sections"))
    {
        return Ok((entries, sections));
    }
    Err(refused_index(text!(
        "the index is not {'index': ",
        Text::from(INDEX.index).repr(),
        ", 'version': ",
        INDEX.version.to_string(),
        "} with a sections list and an entries list"
    )))
}

/// `holds` returns whether `item` is a member of the list `value`, a substring of the text `value` or
/// a key of the object `value`, and `None` for a number, a boolean or null.
fn holds(value: &Value, item: &str) -> Option<bool> {
    let wanted = Value::String(Text::from(item));
    match value {
        Value::Array(items) => Some(items.iter().any(|each| python::same(each, &wanted))),
        Value::String(text) => Some(text.contains(&Text::from(item))),
        Value::Object(object) => Some(object.get(item).is_some()),
        _ => None,
    }
}

/// `check_rehearsal` checks the rehearsal in `entry`, its `paths` against `defined`, and what the
/// status `VERIFIED` or `VERIFIED WITH LIMITATIONS` needs: a `MET` rehearsal, limitations exactly for
/// `VERIFIED WITH LIMITATIONS`, the tabletop rung, a path, a digest and a revision. A `DRAFT` entry
/// passes once the rehearsal and its paths pass. `check_rehearsal` reads `status` and `rehearsal`
/// first, then `paths` and `file`. Every value of `entry` nests within [`crate::json::MAX_DEPTH`]
/// levels, the JSON reader's limit, since a refusal writes a value by recursion.
///
/// # Errors
///
/// `check_rehearsal` returns [`Refusal::refused`] under the runbook index for the first rule broken,
/// and [`Refusal::fault`] for a missing member it reads, for `paths` that [`python::iterated`] cannot
/// iterate or that hold a list or an object, for unknown paths of two kinds that Python cannot order or
/// with a `NaN` beside another number, for `rungs` of a number, a boolean or null, and for a status
/// other than `DRAFT` and the two verified ones once the paths pass.
pub fn check_rehearsal(
    name: &Text,
    entry: &Object,
    defined: &BTreeSet<String>,
) -> Result<(), Refusal> {
    let (status, held) = (member(entry, "status")?, member(entry, "rehearsal")?);
    let rehearsal = match held {
        Value::Object(rehearsal) => rehearsal_members(rehearsal),
        _ => None,
    };
    if rehearsal.is_none() && *held != Value::Null {
        return Err(unrehearsed(name));
    }
    if let Some(members) = rehearsal {
        rehearsed(name, members)?;
    }
    let paths = member(entry, "paths")?;
    let unknown = unanchored(name, paths, defined)?;
    let file = member(entry, "file")?;
    need_index(unknown.is_empty(), || {
        text!(
            "runbook ",
            name,
            " paths ",
            python::repr(&Value::Array(unknown)),
            " are no anchors of ",
            python::str_of(file)
        )
    })?;
    if matches!(status, Value::String(status) if *status == "DRAFT") {
        return Ok(());
    }
    verified_status(
        name,
        entry,
        status,
        rehearsal.map(|[.., result]| result),
        file,
    )
}

/// The refusal of a `rehearsal` of the runbook `name` that is neither null nor an object of exactly
/// [`REHEARSAL_KEYS`].
fn unrehearsed(name: &Text) -> Refusal {
    refused_index(text!(
        "runbook ",
        name,
        " rehearsal is neither null nor ",
        listed(REHEARSAL_KEYS)
    ))
}

/// The refusal of a `verified_revision` of the runbook `name` that [`revised`] refuses.
fn unrevised(name: &Text) -> Refusal {
    refused_index(text!(
        "runbook ",
        name,
        " verified_revision is neither null nor a commit"
    ))
}

/// Whether `revision` is null or a text that [`COMMIT`] matches whole.
fn revised(revision: &Value) -> bool {
    match revision {
        Value::Null => true,
        Value::String(revision) => COMMIT.fullmatch(revision),
        _ => false,
    }
}

/// `entry_place` names the member at fault behind `refusal` where it is the refusal of an entry's
/// `verified_revision` or of the keys of its `rehearsal`: the member of the first such entry of
/// `entries`, as a path from the index's top with the entries counted from 0, with what a
/// `verified_revision` holds and takes or the key a `rehearsal` lacks or does not take. It returns
/// `None` for every other refusal.
pub fn entry_place(entries: &[Value], refusal: &Refusal) -> Option<Text> {
    entries.iter().enumerate().find_map(|(index, entry)| {
        let Value::Object(entry) = entry else {
            return None;
        };
        let Some(Value::String(name)) = entry.get("id") else {
            return None;
        };
        let revision = entry.get("verified_revision");
        if let Some(held) = revision.filter(|held| !revised(held) && *refusal == unrevised(name)) {
            let path = format!("entries[{index}].verified_revision");
            let taken = "null or the commit the rehearsal ran at, 40 digits of 0-9 and a-f, which \
                         the runbook's Revision row is not";
            return Some(inputs::holds(&path, held, taken));
        }
        match entry.get("rehearsal") {
            Some(Value::Object(held)) if *refusal == unrehearsed(name) => inputs::miskeyed(
                &format!("entries[{index}].rehearsal"),
                held,
                &REHEARSAL_KEYS,
            ),
            _ => None,
        }
    })
}

/// `rehearsal_members` returns the members of `rehearsal` in the order of [`REHEARSAL_KEYS`] where
/// `rehearsal` holds those keys and no other.
fn rehearsal_members(rehearsal: &Object) -> Option<[&Value; 5]> {
    if rehearsal.len() != REHEARSAL_KEYS.len() {
        return None;
    }
    let [
        Some(author),
        Some(date),
        Some(executor),
        Some(record),
        Some(result),
    ] = REHEARSAL_KEYS.map(|key| rehearsal.get(key))
    else {
        return None;
    };
    Some([author, date, executor, record, result])
}

/// `unanchored` returns the distinct members of `paths` that are no text of `defined`: the texts in
/// code point order, or the other members in the order [`python::less`] gives, where members that
/// [`python::same`] holds equal count once as the first of them. It returns a fault where
/// [`python::iterated`] cannot iterate `paths`, where `paths` holds a list or an object, and, among the
/// members it would return, where two are of kinds Python cannot order (a text, null, and a number or
/// a boolean) or where a `NaN` stands beside a number that is no `NaN`.
fn unanchored(
    name: &Text,
    paths: &Value,
    defined: &BTreeSet<String>,
) -> Result<Vec<Value>, Refusal> {
    let fault = |rest: &str| Refusal::fault(text!("runbook ", name, " paths ", rest));
    let named = python::iterated(paths).ok_or_else(|| fault("are no iterable"))?;
    let mut texts: BTreeSet<&Text> = BTreeSet::new();
    let (mut null, mut numbers): (bool, Vec<&Value>) = (false, Vec::new());
    for path in named.iter() {
        match path {
            Value::Array(_) | Value::Object(_) => {
                return Err(fault("hold a member that has no hash"));
            }
            Value::String(text) => {
                if !text.to_str().is_some_and(|text| defined.contains(text)) {
                    texts.insert(text);
                }
            }
            Value::Null => null = true,
            Value::Bool(_) | Value::Integer(_) | Value::Float(_) => numbers.push(path),
        }
    }
    let kinds =
        usize::from(!texts.is_empty()) + usize::from(null) + usize::from(!numbers.is_empty());
    if kinds > 1 {
        return Err(fault("hold members that Python cannot order"));
    }
    let nan = |path: &&Value| matches!(path, Value::Float(float) if float.is_nan());
    if numbers.iter().any(nan) {
        if !numbers.iter().all(nan) {
            return Err(fault("hold a NaN beside another number"));
        }
        numbers.truncate(1);
    }
    // With no NaN among two or more members, `python::less` orders every pair of `numbers`, and the
    // stable sort keeps members that `python::same` holds equal adjacent in their first order.
    numbers.sort_by(|left, right| {
        if python::less(left, right) == Some(true) {
            std::cmp::Ordering::Less
        } else if python::less(right, left) == Some(true) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    numbers.dedup_by(|later, earlier| python::same(earlier, later));
    let null = null.then_some(Value::Null);
    Ok(texts
        .into_iter()
        .map(|text| Value::String(text.clone()))
        .chain(numbers.into_iter().cloned())
        .chain(null)
        .collect())
}

fn rehearsed(
    name: &Text,
    [author, date, executor, record, result]: [&Value; 5],
) -> Result<(), Refusal> {
    let refusing = |rest: &str| text!("runbook ", name, rest);
    need_index(digest(record), || {
        refusing(" rehearsal record_sha256 is no SHA-256")
    })?;
    need_index(filled(executor) && filled(author), || {
        refusing(" rehearsal names no executor and author handle")
    })?;
    need_index(dated(date), || {
        refusing(" rehearsal date is no YYYY-MM-DD calendar date")
    })?;
    need_index(among(result, &RESULTS), || {
        text!(
            "runbook ",
            name,
            " rehearsal result is none of ",
            listed(RESULTS)
        )
    })?;
    let same = matches!((executor, author),
        (Value::String(executor), Value::String(author)) if same_person(executor, author));
    need_index(!same, || {
        refusing(
            " was rehearsed by its author: a rehearsal counts only when someone other than the author \
             executes it",
        )
    })
}

fn verified_status(
    name: &Text,
    entry: &Object,
    status: &Value,
    result: Option<&Value>,
    file: &Value,
) -> Result<(), Refusal> {
    let limited = match status {
        Value::String(status) => VERIFIED
            .iter()
            .find(|(key, _)| *status == *key)
            .map(|&(_, limited)| limited),
        _ => None,
    }
    .ok_or_else(|| {
        Refusal::fault(text!(
            "runbook ",
            name,
            " status ",
            python::repr(status),
            " is no verified status"
        ))
    })?;
    let shown = python::str_of(status);
    let reads = |rest: &str| text!("runbook ", name, " reads ", &shown, rest);
    let met = matches!(result, Some(Value::String(result)) if *result == "MET");
    need_index(met, || reads(" without a MET rehearsal"))?;
    need_index(
        python::truthy(member(entry, "limitations")?) == limited,
        || {
            reads(if limited {
                " without limitations"
            } else {
                " with limitations"
            })
        },
    )?;
    let rungs = member(entry, "rungs")?;
    let tabletop = holds(rungs, "tabletop")
        .ok_or_else(|| Refusal::fault(text!("runbook ", name, " rungs are no container")))?;
    need_index(tabletop, || reads(" without the tabletop rung"))?;
    need_index(python::truthy(member(entry, "paths")?), || {
        text!(
            "runbook ",
            name,
            " reads ",
            &shown,
            ", but its rehearsal names no path of ",
            python::str_of(file)
        )
    })?;
    let recorded = *member(entry, "verified_sha256")? != Value::Null
        && *member(entry, "verified_revision")? != Value::Null;
    need_index(recorded, || {
        reads(" without a verified digest and revision")
    })
}

/// `check_entry` returns the reasons `entry` reads STALE, joined by `; `, or `None`, with the text of
/// its runbook file, which [`runbook_file`] reads under `root`.
///
/// `linked` maps each runbook id to the sorted ids of the alarm catalog rows that name it, or is `None`
/// while the catalog is absent. `readme` returns the README's text, or `None` for an absent README.
/// `sections` returns the map [`super::check_sections`] gives for the index's sections list over the
/// README text handed to it, using `seen` and `sources`. `check_entry` calls both only for an entry
/// whose `verified_sha256` is a nonempty text and whose runbook cites a README anchor, the whole
/// README's empty anchor among them: `readme` once for [`cited_sections`] and once more, for the stale
/// reason where a cited anchor is missing, and otherwise ahead of one call of `sections` with the text
/// that second call returned, for [`bound_sources`]. The caller keeps each function's result for one
/// check and hands both the `seen` and `sources` of that check. `root` and the root of `sources` are
/// one absolute, resolved path, shared by the runbook's read and the repository's reads. A refusal
/// writes a value of `entry` by recursion, so each value nests within [`crate::json::MAX_DEPTH`]
/// levels, the JSON reader's limit. `sources` reads
/// the repository: the actions' anchors can start Git, Cargo and the lister on the
/// conditions [`check_action`] states; [`cited_readings`] reads Git's listing through `sources`, which
/// starts Git where `sources` holds no listing yet, and placing a cited Rust source in a build can start
/// Cargo and the lister.
///
/// # Errors
///
/// `check_entry` returns [`Refusal::refused`] under the runbook index for the first rule broken: the
/// entry's keys, its id, its file, its kind, its kind against the file's name, its status, the status
/// its runbook's header states ([`stated_status`]) where that is another word of [`STATUSES`], its actions'
/// shape, the runbook's unplaced Rust sources, untracked links, lines read in part, shared tails and
/// loose citations, its alarms, with `linked` its unknown alarms and its alarms against the catalog's
/// rows, its digest, its revision, its rungs, its paths and limitations, and, behind every other
/// rule and for an entry with no stale reason alone, a line of a `VERIFIED` entry's page that looks
/// like a step heading and is none, and the step headings its paths leave out. It propagates each
/// callee's refusal or fault with its own subject: [`runbook_file`] after the file's rule,
/// [`check_action`] for each action in the actions' order after their shape, [`cited_readings`] ahead of
/// the unplaced sources, [`check_rehearsal`] after the paths and limitations, and after
/// `check_rehearsal` [`cited_anchors`], `readme`, `sections` and [`rested_digest`]. It returns
/// [`Refusal::fault`] where the directory of the entry's file holds a lone surrogate, after the
/// actions' checks.
pub fn check_entry(
    entry: &Value,
    linked: Option<&BTreeMap<Text, Vec<Text>>>,
    root: &Path,
    mut readme: impl FnMut() -> Result<Option<String>, Refusal>,
    mut sections: impl FnMut(Option<&str>, &mut Seen, &mut Sources) -> Result<Sections, Refusal>,
    seen: &mut Seen,
    sources: &mut Sources,
) -> Result<(Option<Text>, String), Refusal> {
    let entry = match entry {
        Value::Object(entry) if keyed(entry, &ENTRY_KEYS) => entry,
        _ => return Err(refused_index(text!("an entry is not ", listed(ENTRY_KEYS)))),
    };
    let id = member(entry, "id")?;
    let name = match id {
        Value::String(name) if runbook_slug(id) => name,
        _ => {
            return Err(refused_index(text!(
                "runbook id ",
                python::repr(id),
                " is no slug"
            )));
        }
    };
    let file = member(entry, "file")?;
    let path = match file {
        Value::String(path) if filled(file) => path,
        _ => return Err(refused_index(text!("runbook ", name, " names no file"))),
    };
    let (data, content) = runbook_file(name, path, root, INPUT_LIMIT)?;
    let defined = anchors(&content);
    kinds(name, entry, path)?;
    let status = member(entry, "status")?;
    need_index(among(status, &STATUSES), || {
        text!("runbook ", name, " status is none of ", listed(STATUSES))
    })?;
    let differs = |cell: &&str| STATUSES.contains(cell) && !among(status, &[*cell]);
    if let Some(cell) = stated_status(&judged(&content, false))
        .into_iter()
        .find(differs)
    {
        return Err(refused_index(text!(
            "runbook ",
            name,
            "'s page states the status ",
            cell,
            " and its index entry stores ",
            python::str_of(status)
        )));
    }
    let mut stale = acted(name, entry, status, &content, path, seen, sources)?;
    alarmed(name, entry, linked)?;
    fields(name, entry)?;
    check_rehearsal(name, entry, &defined)?;
    if let Value::String(recorded) = member(entry, "verified_sha256")?
        && !recorded.is_empty()
    {
        let cited = cited_anchors(&content)?;
        let read = if cited.is_empty() { None } else { readme()? };
        let (parts, missing) = cited_sections(&cited, read.as_deref());
        if !missing.is_empty() {
            let again = readme()?;
            stale.insert(
                0,
                text!(
                    "runbook ",
                    name,
                    " is STALE: it links ",
                    README,
                    " sections ",
                    listed(&missing),
                    ", which ",
                    unresolved(again.as_deref(), "the README no longer holds")
                ),
            );
        } else {
            let bound = if cited.is_empty() {
                Vec::new()
            } else {
                let read = readme()?;
                let found = sections(read.as_deref(), seen, sources)?;
                bound_sources(&cited, read.as_deref(), &found)
            };
            if *recorded != rested_digest(&data, &parts, &bound)?.as_str() {
                let mut rests = text!(path);
                if !cited.is_empty() {
                    rests = text!(
                        rests,
                        " or the ",
                        README,
                        " sections it links ",
                        listed(&cited)
                    );
                }
                if !bound.is_empty() {
                    rests = text!(
                        rests,
                        " or a source those sections cite ",
                        listed(bound.iter().map(|(source, _, _)| source))
                    );
                }
                stale.insert(
                    0,
                    text!(
                        "runbook ",
                        name,
                        " is STALE: ",
                        rests,
                        " changed after its verified_sha256 was recorded"
                    ),
                );
            }
        }
    }
    if stale.is_empty() {
        unexercised(name, entry, status, &content, path)?;
    }
    let why = (!stale.is_empty()).then(|| Text::join("; ", &stale));
    Ok((why, content))
}

/// `unexercised` refuses an entry that reads `VERIFIED` while its `paths` leave out the anchor of a
/// step heading of `content`, the text of its runbook at `path`, as [`steps`] reads them. The
/// refusal lists the anchors left out in the page's order. An entry of another status passes, so
/// an entry that reads `VERIFIED WITH LIMITATIONS` may list part of its file's steps.
/// [`check_entry`] checks step coverage when the recorded digests match the corresponding file
/// digests, and marks the entry `STALE` if the page gained a step after the digest was recorded.
///
/// Ahead of that count, `unexercised` refuses a `VERIFIED` entry over a page that holds a line
/// which looks like a step heading and is none the rule counts, with a sentence that names the
/// first such line by its number, counted from 1, and its text and says nothing of the rehearsal.
fn unexercised(
    name: &Text,
    entry: &Object,
    status: &Value,
    content: &str,
    path: &Text,
) -> Result<(), Refusal> {
    if !among(status, &["VERIFIED"]) {
        return Ok(());
    }
    let steps = steps(content).map_err(|(number, line)| {
        refused_index(text!(
            "runbook ",
            name,
            " reads VERIFIED, and line ",
            number.to_string(),
            " of ",
            path,
            " looks like a step heading that the check counts as none: ",
            Text::from(line).repr(),
            ". The check counts a line that opens with `### Step` and a label of letters, digits ",
            "and hyphens that holds a digit, outside fenced blocks and comments: write a step so ",
            "and reword any other line. An entry that reads VERIFIED WITH LIMITATIONS is taken ",
            "over such a page"
        ))
    })?;
    let paths = member(entry, "paths")?;
    let left: Vec<Value> = steps
        .into_iter()
        .filter(|anchor| holds(paths, anchor) != Some(true))
        .map(|anchor| Value::String(Text::from(anchor.as_str())))
        .collect();
    need_index(left.is_empty(), || {
        text!(
            "runbook ",
            name,
            " reads VERIFIED and its paths leave out the steps ",
            python::repr(&Value::Array(left)),
            " of ",
            path,
            ": a rehearsal that leaves a step unexercised records VERIFIED WITH LIMITATIONS"
        )
    })
}

/// `steps` returns the anchors of the step headings of `content` in the page's order: each
/// heading of level three that [`marks`] reads on a line `STEP` matches, so a heading inside a
/// fenced block or a comment block of that scan, or one that opens with another word, as
/// `### Step-down of a host` does, is none.
///
/// # Errors
///
/// `steps` reads every line of `content` as raw text, inside a fence, a comment, a quote and a
/// list as well, and returns the first line `STEPLIKE` matches that is no such heading, with its
/// number counted from 1. So each line of a page that looks like a step heading is a step the
/// caller counts, whatever the scan of the page hides or the page renders.
fn steps(content: &str) -> Result<Vec<String>, (usize, &str)> {
    let page = lines(content);
    let mut counted = BTreeSet::new();
    let mut named = BTreeSet::new();
    let mut anchors = Vec::new();
    for (line, anchor, level) in marks(content) {
        if level == 3 && STEP.is_match(page[line]) {
            counted.insert(line);
            anchors.push(anchor);
        } else if level > 0 && stepped(&anchor) {
            named.insert(line);
        }
    }
    let shown: Vec<Cow<'_, str>> = (page.iter().enumerate())
        .map(
            |(at, line)| match line.contains('&').then(|| unescape(line)) {
                None => Cow::Borrowed(*line),
                Some(Ok(text)) => Cow::Owned(text.replace(['\n', '\r'], " ")),
                Some(Err(_)) => {
                    named.insert(at);
                    Cow::Borrowed(*line)
                }
            },
        )
        .collect();
    if shown.iter().any(|line| matches!(line, Cow::Owned(_))) {
        for (line, anchor, level) in marks(&shown.join("\n")) {
            if level > 0 && stepped(&anchor) {
                named.insert(line);
            }
        }
    }
    let decoded: Vec<&str> = shown.iter().map(AsRef::as_ref).collect();
    let texts = raised(&decoded);
    let headed: String = (texts.iter())
        .map(|(_, text)| format!("# {text}\n"))
        .collect();
    for (row, anchor, _) in marks(&headed) {
        if stepped(&anchor) {
            named.insert(texts[row].0);
        }
    }
    for (row, line) in headed.lines().enumerate() {
        if STEPLIKE.is_match(line) {
            named.insert(texts[row].0);
        }
    }
    let stray = page.iter().enumerate().find(|(at, line)| {
        let like = || STEPLIKE.is_match(line) || STEPLIKE.is_match(decoded[*at]);
        !counted.contains(at) && (named.contains(at) || like())
    });
    match stray {
        Some((at, line)) => Err((at + 1, line)),
        None => Ok(anchors),
    }
}

fn stepped(anchor: &str) -> bool {
    let mut plain = anchor.chars().filter(|mark| *mark != '_');
    plain.by_ref().take(4).eq("step".chars()) && matches!(plain.next(), None | Some('-'))
}

/// `folder` returns the directory of `path`, a file that [`runbook_file`] admitted under the runbooks'
/// directory, so its last `/` ends a component that is neither empty nor `.`.
fn folder(name: &Text, path: &Text) -> Result<String, Refusal> {
    let (head, _) = path.rpartition(b'/');
    head.to_str().map(str::to_owned).ok_or_else(|| {
        Refusal::fault(text!(
            "the directory of runbook ",
            name,
            "'s file ",
            path.repr(),
            " holds a lone surrogate"
        ))
    })
}

fn kinds(name: &Text, entry: &Object, path: &Text) -> Result<(), Refusal> {
    let kind = member(entry, "kind")?;
    need_index(among(kind, &["procedure", "investigation"]), || {
        text!(
            "runbook ",
            name,
            " kind is neither procedure nor investigation"
        )
    })?;
    let (_, last) = path.rpartition(b'/');
    let guide = last.to_str().is_some_and(|last| GUIDE.is_match(last));
    let investigation = matches!(kind, Value::String(kind) if *kind == "investigation");
    need_index(guide == investigation, || {
        text!(
            "runbook ",
            name,
            " kind is ",
            python::str_of(kind),
            ", but its file ",
            path,
            " is ",
            if guide { "a" } else { "no" },
            " route guide: a file `RB-route-<route>.md` is an investigation guide and every other ",
            "runbook a procedure"
        )
    })
}

/// `acted` returns the STALE reasons of the entry's actions in the actions' order, once the actions
/// and the sources that `content` cites pass.
fn acted(
    name: &Text,
    entry: &Object,
    status: &Value,
    content: &str,
    path: &Text,
    seen: &mut Seen,
    sources: &mut Sources,
) -> Result<Vec<Text>, Refusal> {
    let actions = match member(entry, "actions")? {
        Value::Array(actions) => actions
            .iter()
            .map(|action| match action {
                Value::Object(action) if keyed(action, &ACTION_KEYS) => Some(action),
                _ => None,
            })
            .collect::<Option<Vec<_>>>(),
        _ => None,
    };
    let Some(actions) = actions else {
        return Err(refused_index(text!(
            "runbook ",
            name,
            " actions are no ",
            listed(ACTION_KEYS),
            " list"
        )));
    };
    let verified = !matches!(status, Value::String(status) if *status == "DRAFT");
    let mut stale = Vec::new();
    for action in &actions {
        stale.extend(check_action(name, action, verified, seen, sources)?);
    }
    let anchored = actions
        .iter()
        .map(|action| match action.get("path") {
            Some(Value::String(path)) => Ok(path.clone()),
            _ => Err(Refusal::fault(text!(
                "an action of runbook ",
                name,
                " resolved with a path that is no text"
            ))),
        })
        .collect::<Result<Vec<_>, _>>()?;
    cited(name, content, &anchored, path, sources)?;
    Ok(stale)
}

/// `cited` holds the sources that `content`, the runbook at `path`, cites to the anchors `anchored`
/// of its entry's actions.
fn cited(
    name: &Text,
    content: &str,
    anchored: &[Text],
    path: &Text,
    sources: &mut Sources,
) -> Result<(), Refusal> {
    // The runbook's rule holds under each reading of its citations.
    let readings = cited_readings(content, anchored, &folder(name, path)?, sources)?;
    for (loose, citations) in readings {
        cited_in(name, loose, citations)?;
    }
    Ok(())
}

/// `cited_in` holds the runbook `name` to one reading of its citations: `loose` holds the citations
/// that no action of its entry anchors.
fn cited_in(name: &Text, loose: Vec<String>, citations: super::Citations) -> Result<(), Refusal> {
    let runbook = |rest: Text| text!("runbook ", name, rest);
    need_index(citations.unplaced.is_empty(), || {
        runbook(text!(
            " cites a Rust source this check cannot place in a build: ",
            Text::join("; ", &citations.unplaced)
        ))
    })?;
    need_index(citations.links.is_empty(), || {
        runbook(text!(
            " links the source files ",
            listed(&citations.links),
            ", which git does not track: a local link to a `.rs` or `.py` file names a file of the ",
            "revision by its path from the runbook's directory"
        ))
    })?;
    need_index(citations.unread.is_empty(), || {
        let lines: Vec<String> = citations.unread.iter().map(usize::to_string).collect();
        runbook(text!(
            " names a source file on a line this check does not read in full (line ",
            lines.join(", "),
            "): a line that names a `.rs` or `.py` file keeps to plain text"
        ))
    })?;
    need_index(citations.shared.is_empty(), || {
        runbook(text!(
            " cites ",
            listed(&citations.shared),
            ", each of which names more than one production source: a runbook cites a source by a ",
            "path that names one file"
        ))
    })?;
    need_index(loose.is_empty(), || {
        runbook(text!(
            " cites the production sources ",
            listed(&loose),
            ", which no action of its entry anchors: a runbook anchors one declaration of each ",
            "production source file it cites by path"
        ))
    })
}

fn texts(value: &Value) -> Option<Vec<&Text>> {
    let Value::Array(items) = value else {
        return None;
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(text) if filled(item) => Some(text),
            _ => None,
        })
        .collect()
}

fn alarmed(
    name: &Text,
    entry: &Object,
    linked: Option<&BTreeMap<Text, Vec<Text>>>,
) -> Result<(), Refusal> {
    let alarms = texts(member(entry, "alarms")?);
    need_index(alarms.is_some(), || {
        text!("runbook ", name, " alarms are no list of alarm ids")
    })?;
    let (Some(mut alarms), Some(linked)) = (alarms, linked) else {
        return Ok(());
    };
    let known: BTreeSet<&Text> = linked.values().flatten().collect();
    let unknown: BTreeSet<&Text> = alarms
        .iter()
        .copied()
        .filter(|alarm| !known.contains(alarm))
        .collect();
    need_index(unknown.is_empty(), || {
        text!("runbook ", name, " names unknown alarms ", listed(&unknown))
    })?;
    alarms.sort();
    let rows = linked.get(name).map_or(&[][..], Vec::as_slice);
    need_index(alarms.iter().copied().eq(rows.iter()), || {
        text!(
            "runbook ",
            name,
            " names alarms ",
            listed(&alarms),
            ", but the alarm catalog rows that link it are ",
            listed(rows)
        )
    })
}

fn fields(name: &Text, entry: &Object) -> Result<(), Refusal> {
    let runbook = |rest: &str| text!("runbook ", name, rest);
    let recorded = member(entry, "verified_sha256")?;
    need_index(*recorded == Value::Null || digest(recorded), || {
        runbook(" verified_sha256 is neither null nor a SHA-256")
    })?;
    if !revised(member(entry, "verified_revision")?) {
        return Err(unrevised(name));
    }
    let rungs = match member(entry, "rungs")? {
        Value::Array(rungs) => rungs
            .iter()
            .map(|rung| match rung {
                Value::String(rung) if RUNGS.iter().any(|known| *rung == *known) => Some(rung),
                _ => None,
            })
            .collect::<Option<Vec<_>>>(),
        _ => None,
    };
    let distinct = rungs.is_some_and(|rungs| {
        let count = rungs.len();
        rungs.into_iter().collect::<BTreeSet<_>>().len() == count
    });
    need_index(distinct, || {
        text!(
            "runbook ",
            name,
            " rungs are no distinct list of ",
            listed(RUNGS)
        )
    })?;
    let lists =
        texts(member(entry, "paths")?).is_some() && texts(member(entry, "limitations")?).is_some();
    need_index(lists, || {
        runbook(" paths and limitations are no lists of text")
    })
}

#[cfg(test)]
#[path = "entry_tests.rs"]
mod tests;
