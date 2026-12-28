//! The pointer rule's comparison with the merge base: what stands under a credit. A row
//! `credited` at the base and a lane-backed property `held-bounded` there keep each compared item
//! as the base has it, unless the head resets the status or, for a property, names another
//! commit in its `check`, which the head's own rule holds to the working tree. A row or a linked
//! property the base lacks enters `open` or `unchecked`, a row comes to read `credited` over the
//! record, the expected outcomes and the blocks the base holds, a status rises beside no other
//! edit of an entry of a ledger the run reads, and no row reads `credited` where a file under the
//! base's `frozen_paths` is not held as the base holds it or the head's list lacks one of its
//! entries: the list of the project file beside the ledger, and the list of each project file
//! that the judge of a `credited` row names. Each of the five is one function, called in that
//! order; the rise is judged over the ledgers of one run together.

use super::fault::Fault;
use super::pointer::shown;
use super::pointer_frozen::{frozen, project_beside};
use super::pointer_items::{
    Items, Registered, differing, member_item, property_items, rest_items, row_items,
};
use super::pointer_ledgers::{Kind, Ledger, entries, entry, olds, refused, shaped};
use super::pointer_links::{HELD_BOUNDED, KEPT, UNCHECKED, check, judge, linked, text};
use super::pointer_sides::Tree;
use super::report::Refusal;
use super::shared::same_json;
use crate::json::{Object, Value};

/// A change under a standing credit that neither resets the status nor brings a new credit.
const CHANGE: &str = "ledger-change";
const CREDITED: &str = "credited";
const OPEN: &str = "open";
/// The words of a refusal of a status that rises beside another edit.
const BESIDE: &str = "rises beside another edit of";
const ALONE: &str = "a change that raises a status changes no other member of an entry";

/// `low` is the status an entry of `kind` enters under, and a reset returns it to.
fn low(kind: Kind) -> &'static str {
    match kind {
        Kind::Verification => OPEN,
        Kind::Formal => UNCHECKED,
    }
}

fn status(entry: &Object) -> Option<&str> {
    text(entry, "status")
}

/// `read` is the status of `entry` as a refusal shows it.
fn read(entry: &Object) -> &str {
    status(entry).unwrap_or("no text")
}

/// `stands` holds for an entry under a credit: a `credited` row, or a lane-backed property that
/// reads `held-bounded`, the one status a lane's credit writes.
fn stands(kind: Kind, entry: &Object) -> bool {
    match kind {
        Kind::Verification => status(entry) == Some(CREDITED),
        Kind::Formal => linked(entry).is_some() && status(entry) == Some(HELD_BOUNDED),
    }
}

/// `standing` lists the ids of the entries of `doc` that stand under a credit.
fn standing(doc: &Value, kind: Kind) -> Vec<&str> {
    let held = entries(doc, kind.member()).into_iter();
    let ids = held.filter(|(_, entry)| stands(kind, entry));
    ids.map(|(id, _)| id).collect()
}

/// `released` holds where the head's entry `new` gives up the credit `old` stands under or
/// brings its own. A row gives it up where it reads `open`. A property gives it up where it
/// reads `unchecked`: one that still links its record is held to the bare form by the head's own
/// rule, and one that drops its link carries no `check`, no `bounds` and nothing at its record
/// file's path. A property brings its own credit where it still links its record and its `check`
/// names another commit than the base's, which the head's own rule holds to the working tree; a
/// base's `check` that names no commit of the checkout's repository, by its whole id, is no sign
/// of another one.
///
/// # Errors
///
/// `released` returns the crash of a question about the base's commit that Git cannot answer.
fn released(
    tree: &Registered,
    ledger: &Ledger,
    id: &str,
    old: &Object,
    new: &Object,
) -> Result<bool, Fault> {
    let bare = |name: &str| new.get(name).is_none_or(|value| *value == Value::Null);
    let side = Tree { side: tree.side };
    Ok(match ledger.kind {
        Kind::Verification => status(new) == Some(OPEN),
        Kind::Formal if status(new) == Some(UNCHECKED) => {
            let file = ledger.beside(&format!("records/properties/{id}.json"));
            linked(new).is_some() || (bare("check") && bare("bounds") && !side.holds(&file))
        }
        Kind::Formal => match (commit(old), commit(new)) {
            (Some(was), Some(is)) if was != is => linked(new).is_some() && side.commits(was)?,
            _ => false,
        },
    })
}

/// `commit` is the commit that the `check` of `entry` names where it has the lane form.
fn commit(entry: &Object) -> Option<&str> {
    check(entry.get("check")).map(|named| named.commit)
}

/// `items` is what the comparison with the merge base holds of an entry: the items of
/// [`row_items`] or of [`property_items`], and behind them what else a credit rests on, a row
/// whole without its `status`, member by member, and a property's `bounds`. The comparison at
/// the commit a `check` names holds the items of [`property_items`] alone.
fn items(kind: Kind, side: &Registered, doc: &Value, entry: &Object) -> Result<Items, Fault> {
    let mut items = match kind {
        Kind::Verification => row_items(side, entry)?,
        Kind::Formal => property_items(side, doc, entry)?,
    };
    match kind {
        Kind::Verification => items.extend(rest_items(entry)),
        Kind::Formal => items.push(member_item(entry, "bounds")),
    }
    Ok(items)
}

/// `kept` refuses each entry that stands at the base and that the head lacks, or holds with
/// another item and does not release. Each entry of the base that stands is held, an id the
/// base holds twice among them. An entry whose id the head's reader takes from no ledger, an
/// empty one or one with a control character, is none a head can hold, and asks nothing of it.
fn kept(
    sides: (&Registered, &Registered),
    then: &Value,
    ledger: &Ledger,
    refusals: &mut Vec<Refusal>,
) -> Result<(), Fault> {
    let (tree, base) = sides;
    let (kind, word) = (ledger.kind, ledger.kind.word());
    for (id, old) in entries(then, kind.member()) {
        if !stands(kind, old) || id.is_empty() || id.contains(char::is_control) {
            continue;
        }
        let gap = match entry(&ledger.doc, kind.member(), id) {
            None => Some(format!("the head holds no such {word}")),
            Some(new) if released(tree, ledger, id, old, new)? => None,
            Some(new) => {
                let was = items(kind, base, then, old)?;
                let is = items(kind, tree, &ledger.doc, new)?;
                let same = |path: &str| Ok(base.side.file(path)? == tree.side.file(path)?);
                differing(&was, &is, same)?.map(|item| format!("{item} differs from the base's"))
            }
        };
        if let Some(gap) = gap {
            let remedy = match kind {
                Kind::Verification => "the head's row does not read open",
                Kind::Formal => "the head brings neither a reset to unchecked nor a new credit",
            };
            let reason = format!("{gap}, where the {word} reads {}, and {remedy}", read(old));
            refusals.push(ledger.refused(CHANGE, id, &reason));
        }
    }
    Ok(())
}

/// `entered` refuses each row, and each lane-backed property, that the base lacks and the head
/// holds under another status than the low one. A property with no link is the formal
/// validator's. Of a ledger that enters the list, the refusal says that the base's list does
/// not name it, where the base may hold the entry in a file no run read.
///
/// Base-held verification rows must have status `open` or `credited`.
fn entered(then: &Value, ledger: &Ledger, refusals: &mut Vec<Refusal>) {
    let (kind, word) = (ledger.kind, ledger.kind.word());
    let lead = match ledger.enters {
        true => format!("the base's list does not name this ledger, so the {word} enters with it"),
        false => format!("the base holds no such {word}"),
    };
    for (id, new) in entries(&ledger.doc, kind.member()) {
        let judged = kind == Kind::Verification || linked(new).is_some();
        let enters = olds(then, kind.member(), id).next().is_none();
        if judged && enters && status(new) != Some(low(kind)) {
            let reason = format!("{lead}, and it enters as {}, not {}", read(new), low(kind));
            refusals.push(ledger.refused(CHANGE, id, &reason));
        }
        let known = [Some(OPEN), Some(CREDITED)].contains(&status(new));
        if kind == Kind::Verification && !enters && !known {
            let held = status(new).map_or_else(|| "no text".to_owned(), shown);
            let reason =
                format!("the base holds the {word}, and it reads {held}, not {OPEN} or {CREDITED}");
            refusals.push(ledger.refused(CHANGE, id, &reason));
        }
    }
}

/// `earned` refuses each row that the base holds under no credit and the head holds as
/// `credited` where an item of its link differs between the merge base and the working tree:
/// the record its judge names, or the expected outcome or the block of a case that record
/// names. The change that credits a row changes nothing the credit rests on. A row whose id the
/// base holds more than once comes to its credit where none of the base's rows of that id reads
/// `credited`, and is held to each of them. The comparison sees the merge base, and not the
/// commit a grader judged; a formal ledger holds no row.
fn earned(
    sides: (&Registered, &Registered),
    then: &Value,
    ledger: &Ledger,
    refusals: &mut Vec<Refusal>,
) -> Result<(), Fault> {
    let (tree, base) = sides;
    let member = Kind::Verification.member();
    for (id, new) in entries(&ledger.doc, member) {
        let before: Vec<&Object> = olds(then, member, id).collect();
        let credited = |row: &&Object| status(row) == Some(CREDITED);
        if !credited(&new) || before.iter().any(credited) {
            continue;
        }
        let is = row_items(tree, new)?;
        for old in before {
            let was = row_items(base, old)?;
            if let Some(item) = differing(&was, &is, |_| Ok(true))? {
                let reason = format!(
                    "the row comes to read credited, and {item} differs from the base's: the change that credits a row changes no item its credit rests on"
                );
                refusals.push(ledger.refused(CHANGE, id, &reason));
                break;
            }
        }
    }
    Ok(())
}

/// `settled` is `doc` without the members a change that raises a status may write: the `status`
/// of each row, and the `status`, `bounds` and `check` of each property that links a record. A
/// property with no link is the formal validator's, and each of its members stays.
fn settled(doc: &Value, kind: Kind) -> Value {
    let mut doc = doc.clone();
    if let Value::Object(members) = &mut doc
        && let Some(Value::Array(held)) = members.get_mut(kind.member())
    {
        for entry in held {
            if let Value::Object(entry) = entry {
                let dropped: &[&str] = match kind {
                    Kind::Verification => &["status"],
                    Kind::Formal if linked(entry).is_some() => &KEPT,
                    Kind::Formal => &[],
                };
                dropped.iter().for_each(|name| drop(entry.remove(name)));
            }
        }
    }
    doc
}

/// What one ledger shows of the rule that a status rises beside no other edit: the entry of it
/// that comes to stand under a credit, as a refusal names it, and whether the ledger changed
/// outside what such a change may write.
pub(super) struct Rise {
    pub rising: Option<String>,
    pub edited: bool,
}

/// `risen` reads the [`Rise`] of `ledger` against its base's document `then`, and refuses a
/// ledger in which an entry of the base comes to stand under a credit beside another edit: a
/// change that raises a status changes a row's `status` alone, or the `status`, `bounds` and
/// `check` of properties that link a record, held or not.
fn risen(then: &Value, ledger: &Ledger, refusals: &mut Vec<Refusal>) -> Rise {
    let (kind, member) = (ledger.kind, ledger.kind.member());
    let rises = |(id, new): &(&str, &Object)| {
        let mut before = olds(then, member, id).peekable();
        stands(kind, new) && before.peek().is_some() && before.all(|old| !stands(kind, old))
    };
    let rising = entries(&ledger.doc, member).into_iter().find(rises);
    let rising = rising.map(|(id, _)| format!("the {} {id}", kind.word()));
    let edited = !same_json(&settled(then, kind), &settled(&ledger.doc, kind));
    if let (Some(rising), true) = (&rising, edited) {
        let reason = format!("the status of {rising} {BESIDE} the ledger: {ALONE}");
        refusals.push(refused(CHANGE, &ledger.path, &reason));
    }
    Rise { rising, edited }
}

/// `beside` refuses each ledger of `rises`, the ledgers one run read with the [`Rise`] of each,
/// that holds another edit while a status rises in another ledger of the run and none in its
/// own, which [`risen`] refused already.
pub(super) fn beside(rises: &[(&Ledger, Rise)], refusals: &mut Vec<Refusal>) {
    let risen = rises.iter().find_map(|(ledger, rise)| {
        let rising = rise.rising.as_ref()?;
        Some(format!("{rising} of {}", ledger.path))
    });
    let Some(risen) = risen else {
        return;
    };
    for (ledger, rise) in rises {
        if rise.edited && rise.rising.is_none() {
            let reason = format!("the status of {risen} {BESIDE} this ledger: {ALONE}");
            refusals.push(refused(CHANGE, &ledger.path, &reason));
        }
    }
}

/// `thaw` says how the frozen paths of the project file at `project` are not held between the
/// base and the working tree: a file under the base's list is not held as the base holds it (a
/// tracked file that differs, a file Git does not track, a file the index holds as unchanged or
/// skipped), that list gives nothing to compare, or the head's list lacks an entry of the
/// base's. Containment is read by the written entry, the `/` behind a directory with it, so a
/// head whose list cannot be read, or that holds a narrower entry, a wider one or the other
/// form of a name in an entry's place, lacks that entry. A list that only gains entries lacks
/// none. `of` stands behind the list's name in the reason: nothing for the project file beside
/// the ledger, and the words that name any other project file.
fn thaw(
    sides: (&Registered, &Registered),
    project: &str,
    of: &str,
) -> Result<Option<String>, Fault> {
    let (tree, base) = sides;
    let listed = frozen(&base.side, project, "base")?;
    let now = frozen(&tree.side, project, "tree")?.unwrap_or_default();
    Ok(match listed {
        Ok(entries) => match entries.iter().find(|entry| !now.contains(entry)) {
            Some(entry) => Some(format!(
                "the head's frozen_paths{of} lack {entry}, which the base's list holds"
            )),
            None => {
                let named = |(file, how): (String, &str)| {
                    format!("{file}, under the base's frozen_paths{of}, {how}")
                };
                base.side.changed(&entries)?.map(named)
            }
        },
        Err(reason) => Some(format!(
            "the base's {project} gives no frozen_paths to compare: {reason}"
        )),
    })
}

/// `named_projects` lists each project file that the judge of a row of `ledger` names, other
/// than the one beside the ledger, once and in the rows' order, with the ids of the `credited`
/// rows whose judges name it, which are none for a file that rows of another status alone name.
/// The command `row` reads the frozen paths of a row's mutant from the project file its judge
/// names, for a row of any status, so the head's own rule reads that list of each such file. A
/// credit of a row rests on that file's list, so the comparison with the base holds each file
/// that a `credited` row names, by [`thawed`].
pub(super) fn named_projects(ledger: &Ledger) -> Vec<(&str, Vec<&str>)> {
    let (kind, beside) = (Kind::Verification, project_beside(ledger));
    let mut named: Vec<(&str, Vec<&str>)> = Vec::new();
    for (id, row) in entries(&ledger.doc, kind.member()) {
        let project = judge(row).and_then(|judge| judge.project);
        let Some(project) = project.filter(|project| *project != beside) else {
            continue;
        };
        let at = named.iter().position(|(held, _)| *held == project);
        let at = at.unwrap_or_else(|| {
            named.push((project, Vec::new()));
            named.len() - 1
        });
        if stands(kind, row) {
            named[at].1.push(id);
        }
    }
    named
}

/// `thawed` refuses a verification ledger whose rows read `credited` where the frozen paths of
/// a project file are not held, by [`thaw`]: of the project file beside the ledger, for every
/// such row, and of each project file that the judge of such a row names, by
/// [`named_projects`], for the rows that name it. A project file that no `credited` row names
/// is held to no list of the base. Each project file whose paths are not held is one refusal.
fn thawed(
    sides: (&Registered, &Registered),
    ledger: &Ledger,
    refusals: &mut Vec<Refusal>,
) -> Result<(), Fault> {
    let credited = standing(&ledger.doc, Kind::Verification);
    if credited.is_empty() {
        return Ok(());
    }
    if let Some(gap) = thaw(sides, &project_beside(ledger), "")? {
        let reason = format!(
            "{gap}, and these rows read credited: {}",
            credited.join(", ")
        );
        refusals.push(refused(CHANGE, &ledger.path, &reason));
    }
    for (project, rows) in named_projects(ledger) {
        if rows.is_empty() {
            continue;
        }
        if let Some(gap) = thaw(sides, project, &format!(" of {project}"))? {
            let reason = format!(
                "{gap}, and these rows, whose judges name that project file, read credited: {}",
                rows.join(", ")
            );
            refusals.push(refused(CHANGE, &ledger.path, &reason));
        }
    }
    Ok(())
}

/// `judgment` adds the refusals of `ledger` against `base`, the merge base's side, and returns
/// its [`Rise`] for the run's other ledgers. The base's document is read by its kind alone, so a
/// base ledger with an entry the head's reader would refuse still holds its other entries. A
/// base that holds no ledger at the ledger's path holds no entry, so each entry enters. A base
/// that holds a ledger of the other kind there is refused where an entry of it stands under a
/// credit, since the head's file holds no entry of that kind; the refusal names each such id
/// once, and one with a control character in its escaped form. A ledger that enters the list
/// ([`Ledger::enters`]) is held to no file of the base: the base's list did not name it, so no
/// run that reads the list held its entries to this rule, and a credit that such a file holds
/// is none the head keeps. Each of its entries enters, as into a ledger the base lacks.
pub(super) fn judgment(
    tree: &Registered,
    base: &Registered,
    ledger: &Ledger,
    refusals: &mut Vec<Refusal>,
) -> Result<Rise, Fault> {
    let stood = match ledger.enters {
        true => None,
        false => shaped(&base.side, &ledger.path)?,
    };
    let then = match stood {
        Some((kind, then)) if kind == ledger.kind => Some(then),
        Some((kind, then)) => {
            let mut named: Vec<String> = Vec::new();
            for id in standing(&then, kind) {
                let id = match id.contains(char::is_control) {
                    true => shown(id),
                    false => id.to_owned(),
                };
                if !named.contains(&id) {
                    named.push(id);
                }
            }
            if !named.is_empty() {
                let reason = format!(
                    "the base holds a ledger of another kind here, and the head holds none of its entries that stand under a credit: {}",
                    named.join(", ")
                );
                refusals.push(refused(CHANGE, &ledger.path, &reason));
            }
            None
        }
        None => None,
    };
    let held = then.is_some();
    let then = then.unwrap_or(Value::Null);
    kept((tree, base), &then, ledger, refusals)?;
    entered(&then, ledger, refusals);
    earned((tree, base), &then, ledger, refusals)?;
    let rise = risen(&then, ledger, refusals);
    if held && ledger.kind == Kind::Verification {
        thawed((tree, base), ledger, refusals)?;
    }
    Ok(rise)
}
