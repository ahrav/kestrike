//! The pointer rule's comparison with the merge base: what stands under a credit. A row
//! `credited` at the base and a lane-backed property held there keep each compared item as the
//! base has it, unless the head resets the status or, for a property, names another commit in
//! its `check`, which the head's own rule holds to the working tree. An entry the base lacks
//! enters `open` or `unchecked`, a status rises beside no other edit of its ledger's entries,
//! and no row reads `credited` where a file under the base's `frozen_paths` differs. Each of the
//! four is one function, called in that order.

use super::fault::Fault;
use super::pointer_frozen::{frozen, pathspec};
use super::pointer_items::{Items, Registered, differing, member_item, property_items, row_items};
use super::pointer_ledgers::{Kind, Ledger, entries, entry, held, refused};
use super::pointer_links::{KEPT, UNCHECKED, linked, text};
use super::report::Refusal;
use super::shared::same_json;
use crate::json::{Object, Value};

/// A change under a standing credit that neither resets the status nor brings a new credit.
const CHANGE: &str = "ledger-change";
const CREDITED: &str = "credited";
const OPEN: &str = "open";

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

/// `stands` holds for an entry under a credit: a `credited` row, or a lane-backed property whose
/// status is other than `unchecked`.
fn stands(kind: Kind, entry: &Object) -> bool {
    match kind {
        Kind::Verification => status(entry) == Some(CREDITED),
        Kind::Formal => linked(entry).is_some() && status(entry) != Some(UNCHECKED),
    }
}

/// `released` holds where the head's entry `new` gives up the credit `old` stands under or
/// brings its own: a row that reads `open`, and a property that still links its record and
/// reads `unchecked` or names another `check` than the base's. The head's own rule holds both
/// forms of a linked property to the working tree.
fn released(kind: Kind, old: &Object, new: &Object) -> bool {
    match kind {
        Kind::Verification => status(new) == Some(OPEN),
        Kind::Formal => {
            let reset = status(new) == Some(UNCHECKED) || new.get("check") != old.get("check");
            linked(new).is_some() && reset
        }
    }
}

/// `items` is what the comparison with the merge base holds of an entry: the items of its link,
/// and behind them its own members that a credit rests on, a row's `witness` and `mutant` and a
/// property's `bounds`. The comparison at the commit a `check` names holds the link's items
/// alone.
fn items(kind: Kind, side: &Registered, doc: &Value, entry: &Object) -> Result<Items, Fault> {
    let (mut items, own): (_, &[&str]) = match kind {
        Kind::Verification => (row_items(side, entry)?, &["witness", "mutant"]),
        Kind::Formal => (property_items(side, doc, entry)?, &["bounds"]),
    };
    items.extend(own.iter().map(|name| member_item(entry, name)));
    Ok(items)
}

/// `kept` refuses each entry that stands at the base and that the head lacks, or holds with
/// another item and does not release.
fn kept(
    sides: (&Registered, &Registered),
    then: &Value,
    ledger: &Ledger,
    refusals: &mut Vec<Refusal>,
) -> Result<(), Fault> {
    let (tree, base) = sides;
    let (kind, word) = (ledger.kind, ledger.kind.word());
    for (id, old) in entries(then, kind.member()) {
        if !stands(kind, old) {
            continue;
        }
        let gap = match entry(&ledger.doc, kind.member(), id) {
            None => Some(format!("the head holds no such {word}")),
            Some(new) if released(kind, old, new) => None,
            Some(new) => {
                let was = items(kind, base, then, old)?;
                differing(&was, &items(kind, tree, &ledger.doc, new)?)
                    .map(|item| format!("{item} differs from the base's"))
            }
        };
        if let Some(gap) = gap {
            let reason = format!(
                "{gap}, where the {word} reads {}, and the head brings neither a reset to {} nor a new credit",
                read(old),
                low(kind)
            );
            refusals.push(ledger.refused(CHANGE, id, &reason));
        }
    }
    Ok(())
}

/// `entered` refuses each row, and each lane-backed property, that the base lacks and the head
/// holds under another status than the low one. A property with no link is the formal
/// validator's.
fn entered(then: &Value, ledger: &Ledger, refusals: &mut Vec<Refusal>) {
    let (kind, word) = (ledger.kind, ledger.kind.word());
    for (id, new) in entries(&ledger.doc, kind.member()) {
        let judged = kind == Kind::Verification || linked(new).is_some();
        let enters = entry(then, kind.member(), id).is_none();
        if judged && enters && status(new) != Some(low(kind)) {
            let reason = format!(
                "the base holds no such {word}, and it enters as {}, not {}",
                read(new),
                low(kind)
            );
            refusals.push(ledger.refused(CHANGE, id, &reason));
        }
    }
}

/// `settled` is `doc` with the members `dropped` removed from each entry of its array `member`:
/// what a change that raises a status leaves as it was.
fn settled(doc: &Value, member: &str, dropped: &[&str]) -> Value {
    let mut doc = doc.clone();
    if let Value::Object(members) = &mut doc
        && let Some(Value::Array(held)) = members.get_mut(member)
    {
        for entry in held {
            if let Value::Object(entry) = entry {
                dropped.iter().for_each(|name| drop(entry.remove(name)));
            }
        }
    }
    doc
}

/// `risen` refuses a ledger in which an entry of the base comes to stand under a credit beside
/// another edit: a change that raises a status changes a row's `status` alone, or a property's
/// `status`, `bounds` and `check`.
fn risen(then: &Value, ledger: &Ledger, refusals: &mut Vec<Refusal>) {
    let (kind, member) = (ledger.kind, ledger.kind.member());
    let rises = |(id, new): &(&str, &Object)| {
        stands(kind, new) && entry(then, member, id).is_some_and(|old| !stands(kind, old))
    };
    let Some((id, _)) = entries(&ledger.doc, member).into_iter().find(rises) else {
        return;
    };
    let dropped: &[&str] = match kind {
        Kind::Verification => &["status"],
        Kind::Formal => &KEPT,
    };
    if !same_json(
        &settled(then, member, dropped),
        &settled(&ledger.doc, member, dropped),
    ) {
        let reason = format!(
            "the status of the {} {id} rises beside another edit of the ledger: a change that raises a status changes no other member of an entry",
            kind.word()
        );
        refusals.push(refused(CHANGE, &ledger.path, &reason));
    }
}

/// `thawed` refuses a verification ledger whose rows read `credited` where a file under the
/// `frozen_paths` of the base's project file is not held as the base holds it (a tracked file
/// that differs, a file Git does not track, a file the index holds as unchanged or skipped),
/// where that list gives nothing to compare, or where the head's list lacks an entry of the
/// base's. Containment is read by the written entry, the `/` behind a directory with it, so a
/// head whose list cannot be read, or that holds a narrower entry, a wider one or the other
/// form of a name in an entry's place, lacks that entry. A list that only gains entries lacks
/// none.
fn thawed(
    sides: (&Registered, &Registered),
    ledger: &Ledger,
    refusals: &mut Vec<Refusal>,
) -> Result<(), Fault> {
    let (tree, base) = sides;
    let rows = entries(&ledger.doc, Kind::Verification.member()).into_iter();
    let credited: Vec<&str> = rows
        .filter(|(_, row)| status(row) == Some(CREDITED))
        .map(|(id, _)| id)
        .collect();
    if credited.is_empty() {
        return Ok(());
    }
    let (project, listed) = frozen(&base.side, ledger, "base")?;
    let now = frozen(&tree.side, ledger, "tree")?.1.unwrap_or_default();
    let gap = match listed {
        Ok(entries) => match entries.iter().find(|entry| !now.contains(entry)) {
            Some(entry) => Some(format!(
                "the head's frozen_paths lack {entry}, which the base's list holds"
            )),
            None => {
                let paths: Vec<&str> = entries.iter().map(|entry| pathspec(entry)).collect();
                base.side.changed(&paths)?.map(|(file, how)| {
                    let file = if file.contains(char::is_control) {
                        format!("{file:?}")
                    } else {
                        file
                    };
                    format!("{file}, under the base's frozen_paths, {how}")
                })
            }
        },
        Err(reason) => Some(format!(
            "the base's {project} gives no frozen_paths to compare: {reason}"
        )),
    };
    if let Some(gap) = gap {
        let reason = format!(
            "{gap}, and these rows read credited: {}",
            credited.join(", ")
        );
        refusals.push(refused(CHANGE, &ledger.path, &reason));
    }
    Ok(())
}

/// `judgment` adds the refusals of `ledger` against `base`, the merge base's side. A base that
/// holds no ledger at the ledger's path holds no entry, so each entry enters. A base that holds
/// a ledger of the other kind there is refused where an entry of it stands under a credit, since
/// the head's file holds no entry of that kind.
pub(super) fn judgment(
    tree: &Registered,
    base: &Registered,
    ledger: &Ledger,
    refusals: &mut Vec<Refusal>,
) -> Result<(), Fault> {
    let then = match held(&base.side, &ledger.path)? {
        Some((kind, then)) if kind == ledger.kind => Some(then),
        Some((kind, then)) => {
            let standing = entries(&then, kind.member()).into_iter();
            let standing: Vec<&str> = standing
                .filter(|(_, old)| stands(kind, old))
                .map(|(id, _)| id)
                .collect();
            if !standing.is_empty() {
                let reason = format!(
                    "the base holds a ledger of another kind here, and the head holds none of its entries that stand under a credit: {}",
                    standing.join(", ")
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
    risen(&then, ledger, refusals);
    if held && ledger.kind == Kind::Verification {
        thawed((tree, base), ledger, refusals)?;
    }
    Ok(())
}
