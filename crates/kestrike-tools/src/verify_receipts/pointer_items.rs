//! The items the pointer rule compares of a ledger entry between two sides, and the two
//! registries an entry's link names on each side: the obligation catalog, read through the
//! catalog's record reader, and the Quint lane's expected-outcome file. A side's registries are
//! read once for every entry that names them. An item is compared as bytes: a JSON value as its
//! text with sorted keys, a file as its content, and `None` where a side lacks it. A lane whose
//! link the rule reads has its items here: [`record_items`] holds the Quint lane's.

use std::cell::OnceCell;

use super::admit::CATALOG;
use super::checker::{Checker, QUINT};
use super::fault::Fault;
use super::pointer_ledgers::entry;
use super::pointer_links::{judge, linked, record, reference, text, texts};
use super::pointer_sides::Side;
use super::shared::Crash;
use crate::json::{self, Object, Value};
use crate::text::text;

/// One side with its two registries.
pub(super) struct Registered<'a> {
    pub side: Side<'a>,
    /// The working tree's catalog as the admission read it, and `None` for a commit's side.
    lent: Option<&'a Value>,
    /// A commit's catalog and the side's Quint expected-outcome file, each read once.
    catalog: OnceCell<Option<Value>>,
    expected: OnceCell<Option<Value>>,
}

impl<'a> Registered<'a> {
    fn new(side: Side<'a>, lent: Option<&'a Value>) -> Self {
        let (catalog, expected) = (OnceCell::new(), OnceCell::new());
        Self {
            side,
            lent,
            catalog,
            expected,
        }
    }

    /// The working tree's side, with `catalog` as the admission read it.
    pub(super) fn tree(side: Side<'a>, catalog: &'a Value) -> Self {
        Self::new(side, Some(catalog))
    }

    /// The side of a commit, whose catalog is read from that commit.
    pub(super) fn at(side: Side<'a>) -> Self {
        Self::new(side, None)
    }

    /// `registry` reads the JSON file at `path` once for this side and keeps it in `cell`.
    fn registry<'s>(
        &'s self,
        cell: &'s OnceCell<Option<Value>>,
        path: &str,
    ) -> Result<Option<&'s Value>, Fault> {
        if cell.get().is_none() {
            let _ = cell.set(self.side.json(path)?);
        }
        Ok(cell.get().and_then(Option::as_ref))
    }

    /// `record` returns the record of the side's catalog whose `id` is `id`, by [`record`]. A
    /// commit's catalog that the catalog's reader refuses holds no record.
    ///
    /// # Errors
    ///
    /// `record` returns the reader's fault for the working tree's catalog.
    pub(super) fn record(&self, id: &str) -> Result<Option<&Value>, Fault> {
        if let Some(catalog) = self.lent {
            return record(catalog, id);
        }
        let catalog = self.registry(&self.catalog, CATALOG)?;
        Ok(catalog.and_then(|catalog| record(catalog, id).ok().flatten()))
    }

    /// `outcome` returns the entry of `case` under `cases` of the side's expected-outcome file
    /// of the Quint lane, the checker's declaration.
    ///
    /// # Errors
    ///
    /// `outcome` returns a crash where the working tree holds no such file that the rule reads:
    /// a regular file of strict JSON that no link leads to.
    fn outcome(&self, case: &str) -> Result<Option<&Value>, Fault> {
        let declared = Checker::of(QUINT)
            .expect("the Quint lane has a checker")
            .declaration();
        let expected = self.registry(&self.expected, declared)?;
        if expected.is_none() && self.lent.is_some() {
            return Err(Crash::new(text!("unreadable ", *declared, " in the working tree")).into());
        }
        let cases = match expected {
            Some(Value::Object(expected)) => expected.get("cases"),
            _ => None,
        };
        Ok(match cases {
            Some(Value::Object(cases)) => cases.get(case),
            _ => None,
        })
    }
}

/// The items of one entry on one side, each under the name a refusal gives it. An item stands
/// behind the item its presence depends on, so two lists differ first at a pair of one name.
pub(super) type Items = Vec<(String, Option<Vec<u8>>)>;

fn shown(value: Option<&Value>) -> Option<Vec<u8>> {
    value.map(|value| json::line_sorted(value).into_bytes())
}

/// `member_item` is the member `name` of `entry` as an item, under the name `its <name>`.
pub(super) fn member_item(entry: &Object, name: &str) -> (String, Option<Vec<u8>>) {
    (format!("its {name}"), shown(entry.get(name)))
}

/// `record_items` adds the record `id` names in the side's catalog, whole, and for a Quint
/// record the expected outcome of each case it names: its tests, then the test of each control.
fn record_items(side: &Registered, id: Option<&str>, items: &mut Items) -> Result<(), Fault> {
    let record = match id {
        Some(id) => side.record(id)?,
        None => None,
    };
    items.push(("the obligation record".into(), shown(record)));
    let Some(Value::Object(record)) = record else {
        return Ok(());
    };
    if text(record, "job") != Some(QUINT) {
        return Ok(());
    }
    let controls = match record.get("controls") {
        Some(Value::Array(controls)) => controls.as_slice(),
        _ => &[],
    };
    let controls = controls.iter().filter_map(|control| match control {
        Value::Object(control) => text(control, "test"),
        _ => None,
    });
    let tests = texts(record.get("tests")).unwrap_or_default();
    for case in tests.into_iter().chain(controls) {
        let name = format!("the expected outcome of the case {case}");
        items.push((name, shown(side.outcome(case)?)));
    }
    Ok(())
}

/// `row_items` is what the rule compares of a credited row: the record its judge names and that
/// record's expected outcomes.
pub(super) fn row_items(side: &Registered, row: &Object) -> Result<Items, Fault> {
    let mut items = Vec::new();
    record_items(side, judge(row).map(|named| named.record), &mut items)?;
    Ok(items)
}

/// `property_items` is what the rule compares of a held property of `ledger`: its `intent.ref`,
/// `name` and `target`, the target's `artifact`, `bounds` and `paths`, the record it names with
/// that record's expected outcomes, and the file at each of the target's paths where those are
/// an array of texts.
pub(super) fn property_items(
    side: &Registered,
    ledger: &Value,
    property: &Object,
) -> Result<Items, Fault> {
    let named = reference(property).map(|named| Value::String(named.clone()));
    let mut items = vec![("its intent.ref".to_owned(), shown(named.as_ref()))];
    for name in ["name", "target"] {
        items.push((format!("its {name}"), shown(property.get(name))));
    }
    let target = text(property, "target").and_then(|id| entry(ledger, "targets", id));
    for name in ["artifact", "bounds", "paths"] {
        let held = target.and_then(|target| target.get(name));
        items.push((format!("its target's {name}"), shown(held)));
    }
    record_items(side, linked(property), &mut items)?;
    for path in texts(target.and_then(|target| target.get("paths"))).unwrap_or_default() {
        items.push((format!("the file {path}"), side.side.file(path)?));
    }
    Ok(items)
}

/// `differing` names the first item of `left` that `right` holds otherwise at its place, or the
/// first item that one of the two holds past the other's end.
pub(super) fn differing<'a>(left: &'a Items, right: &'a Items) -> Option<&'a str> {
    let same = left.iter().zip(right).take_while(|(was, is)| was == is);
    let at = same.count();
    let found = left.get(at).or(right.get(at));
    found.map(|(name, _)| name.as_str())
}
