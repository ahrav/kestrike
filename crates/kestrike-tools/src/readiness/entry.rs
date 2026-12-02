//! This module parses runbook index bytes and checks each entry against its runbook file, the
//! production sources the runbook cites, the alarm catalog's links and the entry's rehearsal. A check
//! applies its rules in a fixed order and returns the first refusal; for a `STALE` entry it lists the
//! digest's reason before the actions' reasons.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::{
    ACTION_KEYS, ENTRY_KEYS, INDEX, INPUT_LIMIT, README, REHEARSAL_KEYS, RESULTS, RUNBOOK_INDEX,
    RUNGS, STATUSES, Sections, Seen, VERIFIED, anchors, bound_sources, check_action, cited_anchors,
    cited_sections, cited_sources, dated, filled, need_index, rested_digest, runbook_file,
    runbook_slug, same_person, unresolved,
};
use crate::classes;
use crate::hit_gate::Refusal;
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::{COMMIT, Sources, digest};
use crate::python;
use crate::recovery_packages;
use crate::text::{Piece, Text, text};

static GUIDE: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"\A(?:RB-route-[A-Za-z0-9][A-Za-z0-9_-]*\.md)\z"));

fn listed<P: Piece>(items: impl IntoIterator<Item = P>) -> String {
    python::repr(&Value::Array(
        items
            .into_iter()
            .map(|item| Value::String(text!(item)))
            .collect(),
    ))
}

fn keyed(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|key| object.get(key).is_some())
}

fn member<'e>(entry: &'e Object, key: &str) -> Result<&'e Value, Refusal> {
    entry
        .get(key)
        .ok_or_else(|| Refusal::fault(text!("the runbook index entry holds no ", key)))
}

fn field<'e>(rehearsal: &'e Object, key: &str) -> Result<&'e Value, Refusal> {
    rehearsal
        .get(key)
        .ok_or_else(|| Refusal::fault(text!("the rehearsal holds no ", key)))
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
    Err(refused(text!(
        "the index is not {'index': ",
        Text::from(INDEX.index).repr(),
        ", 'version': ",
        INDEX.version.to_string(),
        "} with a sections list and an entries list"
    )))
}

fn refused(message: Text) -> Refusal {
    Refusal::refused(text!("malformed ", RUNBOOK_INDEX, ": ", message))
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
/// first, then `paths` and `file`.
///
/// # Errors
///
/// `check_rehearsal` returns [`Refusal::refused`] under the runbook index for the first rule broken,
/// and [`Refusal::fault`] for a missing member it reads, for `paths` that [`python::iterated`] cannot
/// iterate or that hold a list or an object, for unknown paths of two kinds that Python cannot order,
/// for `rungs` of a number, a boolean or null, and for a status other than `DRAFT` and the two
/// verified ones once the paths pass.
pub fn check_rehearsal(
    name: &Text,
    entry: &Object,
    defined: &BTreeSet<String>,
) -> Result<(), Refusal> {
    let (status, held) = (member(entry, "status")?, member(entry, "rehearsal")?);
    let rehearsal = match held {
        Value::Object(rehearsal) if keyed(rehearsal, &REHEARSAL_KEYS) => Some(rehearsal),
        Value::Null => None,
        _ => {
            return Err(refused(text!(
                "runbook ",
                name,
                " rehearsal is neither null nor ",
                listed(REHEARSAL_KEYS)
            )));
        }
    };
    if let Some(rehearsal) = rehearsal {
        rehearsed(name, rehearsal)?;
    }
    let paths = member(entry, "paths")?;
    let unknown = unanchored(name, paths, defined)?;
    let file = python::str_of(member(entry, "file")?);
    need_index(unknown.is_empty(), || {
        text!(
            "runbook ",
            name,
            " paths ",
            python::repr(&Value::Array(unknown)),
            " are no anchors of ",
            &file
        )
    })?;
    if matches!(status, Value::String(status) if *status == "DRAFT") {
        return Ok(());
    }
    verified_status(name, entry, status, rehearsal, &file)
}

/// `unanchored` returns the distinct members of `paths` that are no text of `defined`, in Python's
/// order: members that [`python::equal`] holds equal count once, as the first of them.
fn unanchored(
    name: &Text,
    paths: &Value,
    defined: &BTreeSet<String>,
) -> Result<Vec<Value>, Refusal> {
    let fault = |rest: &str| Refusal::fault(text!("runbook ", name, " paths ", rest));
    let named = python::iterated(paths).ok_or_else(|| fault("are no iterable"))?;
    let mut unknown: Vec<Value> = Vec::new();
    for path in named.iter() {
        if matches!(path, Value::Array(_) | Value::Object(_)) {
            return Err(fault("hold a member that has no hash"));
        }
        let known = matches!(path, Value::String(path) if path.to_str().is_some_and(|path| defined.contains(path)));
        if !known && !unknown.iter().any(|held| python::equal(held, path)) {
            unknown.push(path.clone());
        }
    }
    let mut ordered = true;
    unknown.sort_by(
        |left, right| match (python::less(left, right), python::less(right, left)) {
            (Some(true), _) => std::cmp::Ordering::Less,
            (Some(false), Some(true)) => std::cmp::Ordering::Greater,
            (Some(false), Some(false)) => std::cmp::Ordering::Equal,
            _ => {
                ordered = false;
                std::cmp::Ordering::Equal
            }
        },
    );
    if !ordered {
        return Err(fault("hold members that Python cannot order"));
    }
    Ok(unknown)
}

fn rehearsed(name: &Text, rehearsal: &Object) -> Result<(), Refusal> {
    let refusing = |rest: &str| text!("runbook ", name, rest);
    need_index(digest(field(rehearsal, "record_sha256")?), || {
        refusing(" rehearsal record_sha256 is no SHA-256")
    })?;
    let (executor, author) = (field(rehearsal, "executor")?, field(rehearsal, "author")?);
    need_index(filled(executor) && filled(author), || {
        refusing(" rehearsal names no executor and author handle")
    })?;
    need_index(dated(field(rehearsal, "date")?), || {
        refusing(" rehearsal date is no YYYY-MM-DD calendar date")
    })?;
    need_index(among(field(rehearsal, "result")?, &RESULTS), || {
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
    rehearsal: Option<&Object>,
    file: &Text,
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
    let met = rehearsal.is_some_and(
        |rehearsal| matches!(rehearsal.get("result"), Some(Value::String(result)) if *result == "MET"),
    );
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
            file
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
/// README text, using `seen` and `sources`; `check_entry` passes `sections` the text its call of
/// `readme` returned just ahead. `check_entry` calls `readme` only for an entry that records a
/// digest and whose runbook links a README anchor, once for [`cited_sections`] and once more for its
/// reason or for [`bound_sources`], and calls `sections` only behind that second call where every
/// linked anchor resolves. The caller keeps each function's result for one check and hands both the
/// `seen` and `sources` of that check, whose root is `root`. `sources` reads the repository: the
/// actions' anchors and the runbook's citations can start Git, Cargo, the lister and the Python
/// command on the conditions [`check_action`] and [`cited_sources`] state.
///
/// # Errors
///
/// `check_entry` returns [`Refusal::refused`] under the runbook index for the first rule broken: the
/// entry's keys, its id, its file, the refusals of [`runbook_file`], its kind, its kind against the
/// file's name, its status, its actions' shape, the refusals of [`check_action`] in the actions' order,
/// the runbook's unplaced Rust sources, untracked links, lines read in part, shared tails and loose
/// citations, its alarms, with `linked` its unknown alarms and its alarms against the catalog's rows,
/// its digest, its revision, its rungs, its paths and limitations, and the refusals of
/// [`check_rehearsal`]. It passes on each fault of the functions it calls and of `readme` and
/// `sections`, and returns [`Refusal::fault`] where the directory of the entry's file holds a lone
/// surrogate.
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
        _ => return Err(refused(text!("an entry is not ", listed(ENTRY_KEYS)))),
    };
    let id = member(entry, "id")?;
    let name = match id {
        Value::String(name) if runbook_slug(id) => name,
        _ => {
            return Err(refused(text!(
                "runbook id ",
                python::repr(id),
                " is no slug"
            )));
        }
    };
    let file = member(entry, "file")?;
    let path = match file {
        Value::String(path) if filled(file) => path,
        _ => return Err(refused(text!("runbook ", name, " names no file"))),
    };
    let (data, content) = runbook_file(name, path, root, INPUT_LIMIT)?;
    let defined = anchors(&content);
    kinds(name, entry, path)?;
    let status = member(entry, "status")?;
    need_index(among(status, &STATUSES), || {
        text!("runbook ", name, " status is none of ", listed(STATUSES))
    })?;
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
    let why = (!stale.is_empty()).then(|| Text::join("; ", &stale));
    Ok((why, content))
}

/// `last_name` returns the last component of `path` that is neither empty nor `.`, and an empty text
/// where `path` holds none.
fn last_name(path: &Text) -> Text {
    let mut rest = path.clone();
    loop {
        let (head, tail) = rest.rpartition(b'/');
        if !tail.is_empty() && tail != "." {
            return tail;
        }
        if head.is_empty() && !rest.contains(&Text::from("/")) {
            return Text::new();
        }
        rest = head;
    }
}

fn folder(name: &Text, path: &Text) -> Result<String, Refusal> {
    if !path.contains(&Text::from("/")) {
        return Ok(String::new());
    }
    let (head, _) = path.rpartition(b'/');
    let Some(head) = head.to_str() else {
        return Err(Refusal::fault(text!(
            "the directory of runbook ",
            name,
            "'s file ",
            path.repr(),
            " holds a lone surrogate"
        )));
    };
    let head = format!("{head}/");
    Ok(if head.bytes().all(|byte| byte == b'/') {
        head
    } else {
        head.trim_end_matches('/').to_owned()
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
    let guide = last_name(path)
        .to_str()
        .is_some_and(|last| GUIDE.is_match(last));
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
        return Err(refused(text!(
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
    let (loose, citations) = cited_sources(content, anchored, &folder(name, path)?, sources)?;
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
    let revision = member(entry, "verified_revision")?;
    let committed = match revision {
        Value::Null => true,
        Value::String(revision) => COMMIT.fullmatch(revision),
        _ => false,
    };
    need_index(committed, || {
        runbook(" verified_revision is neither null nor a commit")
    })?;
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
