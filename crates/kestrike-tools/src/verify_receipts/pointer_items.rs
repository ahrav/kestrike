//! The items the pointer rule compares of a ledger entry between two sides, and the two
//! registries an entry's link names on each side: the obligation catalog, read through the
//! catalog's record reader, and the file in which the record's lane declares its outcomes or its
//! rows. A side's registries are
//! read once for every entry that names them. An item is compared as bytes: a JSON value as its
//! text with sorted keys, and `None` where a side lacks it; a file as its content, read on both
//! sides when the comparison reaches it and dropped behind it. The four members that state a
//! held property are the one exception: a member of them that a side lacks reads as `null`, by
//! [`stated`]. A lane whose link the rule reads
//! has its items here: [`record_items`] holds those of the Quint, the TLC, the long-run and the
//! Kani lane.

use std::cell::OnceCell;
use std::collections::HashSet;

use super::admit::{CATALOG, INVENTORY, quint_gates};
use super::checker::{Checker, QUINT};
use super::fault::Fault;
use super::pointer::shown as quoted;
use super::pointer_ledgers::entry;
use super::pointer_links::{assumed, held, judge, linked, record, reference, text, texts};
use super::pointer_sides::Side;
use super::quint_cases::Listed;
use super::records::records_of;
use super::row_kani::KANI;
use super::row_long_run::LONG_RUN;
use super::row_tlc::TLC;
use super::shared::Crash;
use crate::json::{self, Object, Text, Value};
use crate::python;
use crate::text::text;

/// One side with its two registries.
pub(super) struct Registered<'a> {
    pub side: Side<'a>,
    /// The working tree's catalog as the admission read it, and `None` for a commit's side.
    lent: Option<&'a Value>,
    /// A commit's catalog and the side's Quint expected-outcome file, each read once.
    catalog: OnceCell<Option<Value>>,
    expected: OnceCell<Option<Value>>,
    tlc: OnceCell<Option<Value>>,
    kani: OnceCell<Option<Value>>,
    inventory: OnceCell<Option<Value>>,
    /// The `blocked` mapping of the side's expected-outcome file as the lane validates it, read
    /// once, and for a side whose mapping the lane refuses, the lane's fault.
    gates: OnceCell<Result<Object, Fault>>,
}

/// The opening of the item that stands for the block of a case at a commit whose `blocked`
/// mapping the lane refuses. A block that the lane validates is the JSON text of a value, which
/// never opens with the letter `a`, and a case with none is no bytes, so this item equals
/// neither.
const REFUSED: &str = "a blocked mapping that the lane refuses: ";

impl<'a> Registered<'a> {
    fn new(side: Side<'a>, lent: Option<&'a Value>) -> Self {
        let (catalog, expected) = (OnceCell::new(), OnceCell::new());
        Self {
            side,
            lent,
            catalog,
            expected,
            tlc: OnceCell::new(),
            kani: OnceCell::new(),
            inventory: OnceCell::new(),
            gates: OnceCell::new(),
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
    /// commit's catalog that the catalog's reader refuses holds no record, and neither does one
    /// that holds the id twice, where no one record is the record the id names.
    ///
    /// # Errors
    ///
    /// `record` returns the reader's fault for the working tree's catalog.
    pub(super) fn record(&self, id: &str) -> Result<Option<&Value>, Fault> {
        if let Some(catalog) = self.lent {
            return record(catalog, id);
        }
        let catalog = self.registry(&self.catalog, CATALOG)?;
        let named = |record: &&Value| matches!(record, Value::Object(record) if text(record, "id") == Some(id));
        Ok(catalog.and_then(|catalog| {
            let mut records = records_of(catalog).ok()?.iter().filter(named);
            let first = records.next()?;
            records.next().is_none().then_some(first)
        }))
    }

    /// `job` selects this side's declaration for [`QUINT`], [`TLC`] or [`KANI`].
    ///
    /// # Errors
    ///
    /// `expected` returns a crash where the working tree holds no such file that the rule reads:
    /// a regular file of strict JSON that no link leads to.
    fn expected(&self, job: &str) -> Result<Option<&Value>, Fault> {
        let declared = Checker::of(job)
            .expect("the lane has a checker")
            .declaration();
        let cell = match job {
            TLC => &self.tlc,
            KANI => &self.kani,
            _ => &self.expected,
        };
        let expected = self.registry(cell, declared)?;
        if expected.is_none() && self.side.commit.is_none() {
            return Err(Crash::new(text!("unreadable ", *declared, " in the working tree")).into());
        }
        Ok(expected)
    }

    /// `declared` returns the member `name` of the side's [`Registered::expected`] file, where
    /// it is an object.
    ///
    /// # Errors
    ///
    /// `declared` returns the crash of [`Registered::expected`].
    fn declared(&self, job: &str, name: &str) -> Result<Option<&Object>, Fault> {
        let member = match self.expected(job)? {
            Some(Value::Object(expected)) => expected.get(name),
            _ => None,
        };
        Ok(match member {
            Some(Value::Object(member)) => Some(member),
            _ => None,
        })
    }

    /// `outcome` returns the entry of `case` under `cases` of the side's expected-outcome file,
    /// where it is an entry the lane could hold: an object with a text `outcome`. Any other
    /// value there is no expected outcome, as a missing entry is none.
    ///
    /// # Errors
    ///
    /// `outcome` returns the crash of [`Registered::declared`], and a crash where the working
    /// tree's file holds no such entry of the case: an outcome that both sides lack would compare
    /// equal, and a credit would stand on a case with no expected outcome.
    fn outcome(&self, job: &str, case: &Text) -> Result<Option<&Value>, Fault> {
        let cases = self.declared(job, "cases")?;
        let held = cases.and_then(|cases| cases.get_text(case));
        let pinned = |held: &&Value| matches!(held, Value::Object(pin) if matches!(pin.get("outcome"), Some(Value::String(_))));
        let held = held.filter(pinned);
        if held.is_none() && self.side.commit.is_none() {
            let sentence = format!(
                "the expected-outcome file of the working tree holds no outcome of the case {case}, which an entry under a credit names"
            );
            return Err(Crash::new(Text::from(sentence)).into());
        }
        Ok(held)
    }

    /// `qualified` is what the side's inventory declares for `cases` of the job [`LONG_RUN`]: the
    /// lane's `qualified` entry, of whose rows it keeps those alone that hold one of `cases`. A
    /// change of another row of the lane changes nothing of those cases.
    ///
    /// # Errors
    ///
    /// `qualified` returns a crash where the working tree's inventory declares no such lane: a
    /// declaration that both sides lack would compare equal, and a credit would stand on a lane
    /// with no rule.
    fn qualified(&self, cases: &[&Text]) -> Result<Option<Value>, Fault> {
        let inventory = self.registry(&self.inventory, INVENTORY)?;
        let lanes = inventory.and_then(|inventory| held(inventory, "qualified"));
        let mut lane = lanes.and_then(|lanes| held(lanes, LONG_RUN)).cloned();
        if lane.is_none() && self.side.commit.is_none() {
            let sentence = format!(
                "{INVENTORY} of the working tree declares no qualified lane {LONG_RUN}, which an entry under a credit names"
            );
            return Err(Crash::new(Text::from(sentence)).into());
        }
        if let Some(Value::Object(lane)) = &mut lane
            && let Some(Value::Array(rows)) = lane.get_mut("rows")
        {
            let cited = |test: &str| cases.iter().any(|case| **case == test);
            rows.retain(|row| {
                let named = texts(held(row, "tests")).unwrap_or_default();
                named.into_iter().any(cited)
            });
        }
        Ok(lane)
    }

    /// `harnesses` is what the side's Kani declaration holds for `cases`: the lane's release,
    /// package and CBMC arguments, the cover count and the unreachable pin of each case, and the
    /// entry of each family that a case is a band of, with the bands that the cases name and no
    /// other. A band's case is named as the lane's own expansion names it, and an entry of the list
    /// that is no pair is kept with each. A change of another harness or band changes nothing of it.
    ///
    /// # Errors
    ///
    /// `harnesses` returns the crash of [`Registered::expected`].
    fn harnesses(&self, cases: &[&Text]) -> Result<Option<Value>, Fault> {
        let Some(declared) = self.expected(KANI)? else {
            return Ok(None);
        };
        let mut own = Object::new();
        for name in ["kani", "package", "cbmc"] {
            own.insert(name, held(declared, name).cloned().unwrap_or(Value::Null));
        }
        for name in ["singles", "unreachable", "families"] {
            let mut kept = Object::new();
            let listed = match held(declared, name) {
                Some(Value::Object(listed)) => listed,
                _ => &Object::new(),
            };
            for (key, value) in listed.iter() {
                let mut value = value.clone();
                let module = held(&value, "module").map(python::str_of);
                let cited = match (&mut value, module) {
                    (Value::Object(family), Some(module)) => {
                        let Some(Value::Array(bands)) = family.get_mut("bands") else {
                            continue;
                        };
                        let cited = |band: &Value| match band {
                            Value::Array(pair) if pair.len() == 2 => {
                                let (lo, hi) = (python::str_of(&pair[0]), python::str_of(&pair[1]));
                                let name = text!(module, "::", *key, "_units_", lo, "_", hi);
                                cases.contains(&&name)
                            }
                            _ => true,
                        };
                        bands.retain(cited);
                        bands
                            .iter()
                            .any(|band| matches!(band, Value::Array(pair) if pair.len() == 2))
                    }
                    _ => cases.contains(&key),
                };
                if cited {
                    kept.insert(key.clone(), value);
                }
            }
            own.insert(name, Value::Object(kept));
        }
        Ok(Some(Value::Object(own)))
    }

    /// `gates` is the `blocked` mapping of the side's expected-outcome file as the lane
    /// validates it, by [`quint_gates`], read once: the mapping, an empty one for a commit that
    /// holds no such file, or for a side whose mapping the lane refuses, the lane's fault.
    /// A mapping that is no object, that names an undeclared case or that holds an empty gate
    /// is none the lane credits a case under, so it is never read as a mapping with no block.
    ///
    /// # Errors
    ///
    /// `gates` returns the crash of [`Registered::expected`].
    fn gates(&self) -> Result<&Result<Object, Fault>, Fault> {
        if let Some(gates) = self.gates.get() {
            return Ok(gates);
        }
        let gates = match self.expected(QUINT)? {
            Some(expected) => quint_gates(expected),
            None => Ok(Object::new()),
        };
        Ok(self.gates.get_or_init(|| gates))
    }

    /// `block` is the gate of `case` under `blocked` of the side's expected-outcome file, which
    /// decides whether the lane credits the case at all, as a compared item. Each side's
    /// mapping is read through the lane's validation: the gate that the mapping of
    /// [`Registered::gates`] holds for the case, no bytes where it holds none, and at a commit
    /// whose mapping the lane refuses an item under [`REFUSED`], which no item of the working
    /// tree equals. A credit therefore stands over no commit whose mapping the lane refuses,
    /// whatever the head's mapping reads, and over no working tree whose mapping the lane
    /// refuses, whether the case is one of the record a judge names or of a record a row
    /// assumes: the head's own rule asks [`Registered::blocked`] of the first alone.
    ///
    /// # Errors
    ///
    /// `block` returns the crash of [`Registered::gates`], and the lane's fault for a working
    /// tree whose mapping the lane refuses.
    fn block(&self, case: &Text) -> Result<Item, Fault> {
        Ok(match self.gates()? {
            Ok(gates) => shown(gates.get_text(case)),
            Err(fault) if self.side.commit.is_none() => return Err(fault.clone()),
            Err(fault) => Item::Bytes(Some(format!("{REFUSED}{}", fault.reason()).into_bytes())),
        })
    }

    /// `blocked` is the first case of the Quint record `record` that the side's expected-outcome
    /// file blocks, in the record's order, with the count of its cases that file blocks. It is
    /// read from the one copy of the file the side's outcomes are read from, so a credit's
    /// eligibility and its compared items rest on one reading of the declaration, and that
    /// copy's `blocked` mapping is held to the lane's own validation by [`quint_gates`].
    ///
    /// # Errors
    ///
    /// `blocked` returns the crash of [`Registered::expected`] and the fault of [`quint_gates`],
    /// a crash for a mapping that names an undeclared case or an empty gate among them.
    pub(super) fn blocked<'r>(
        &self,
        record: &'r Object,
    ) -> Result<Option<(&'r Text, usize)>, Fault> {
        let gates = match self.expected(QUINT)? {
            Some(expected) => quint_gates(expected)?,
            None => Object::new(),
        };
        let mut gated = cases(record);
        gated.retain(|case| gates.get_text(case).is_some());
        Ok(gated.first().map(|first| (*first, gated.len())))
    }

    /// `unpinned` says of the first case of the Quint record `record` that the lane pins no
    /// outcome for: a case that [`listed_case`] does not find in `listed`, the Quint runner's
    /// listing, by that function's reason, and a case whose entry in the side's
    /// expected-outcome file is not the entry the lane pins for its one listed case, by
    /// [`pinned`]. The lane pins nothing for a case its runner does not list, so a credit
    /// stands over none: a row's credit is held to the listing here, as a property's is where
    /// its target's models are read.
    ///
    /// # Errors
    ///
    /// `unpinned` returns the crash of [`Registered::outcome`].
    pub(super) fn unpinned(
        &self,
        record: &Object,
        listed: &[Listed],
    ) -> Result<Option<String>, Fault> {
        for case in cases(record) {
            let found = match listed_case(listed, case) {
                Ok(found) => found,
                Err(reason) => return Ok(Some(reason)),
            };
            if !self
                .outcome(QUINT, case)?
                .is_some_and(|pin| pinned(pin, found))
            {
                let count = match found.counted {
                    true => "with a positive count of states",
                    false => "with no count",
                };
                return Ok(Some(format!(
                    "the expected outcome of the case {case} is not the entry the lane pins for it: the outcome {:?} {count} and no other member",
                    found.outcome
                )));
            }
        }
        Ok(None)
    }
}

/// `listed_case` is the one case that `listed`, the Quint runner's listing, holds under `case`,
/// a name a record gives one of its cases. Its error is why no case stands for the name: it is
/// no text of the language, or the runner lists it not once. The models a record's cases read
/// and the outcome the lane pins for a case are both read of this one case, so no second
/// reading of a record's cases stands beside it at the head.
pub(super) fn listed_case<'l>(listed: &'l [Listed], case: &Text) -> Result<&'l Listed, String> {
    let Some(name) = case.to_str() else {
        let case = quoted(&case.to_string());
        return Err(format!(
            "its record names the case {case}, which is no text of the language, so the Quint runner lists none under it"
        ));
    };
    let mut named = listed.iter().filter(|listed| listed.name == name);
    match (named.next(), named.next()) {
        (Some(found), None) => Ok(found),
        (found, _) => {
            let how = found.map_or("does not list", |_| "lists more than once");
            let case = quoted(name);
            Err(format!(
                "its record names the case {case}, which the Quint runner {how}"
            ))
        }
    }
}

/// `pinned` holds where `pin` is the entry of the lane's expected-outcome file that the Quint
/// judge takes for `case`: an object whose `outcome` is the case's, with a `distinct` that is a
/// positive integer where the lane counts the case's states and none otherwise, and with no
/// other member. The judge holds its whole registry to these conditions over its own listing of
/// the runner's cases; the rule holds the one entry of a case that a credit names.
fn pinned(pin: &Value, case: &Listed) -> bool {
    let Value::Object(pin) = pin else {
        return false;
    };
    let outcome = matches!(pin.get("outcome"), Some(Value::String(held)) if held.to_str() == Some(case.outcome.as_str()));
    let count = pin.get("distinct");
    let positive = count.is_none_or(
        |count| matches!(count, Value::Integer(count) if *count > json::Integer::from(0u64)),
    );
    let known = |(member, _): &(Text, Value)| *member == "outcome" || *member == "distinct";
    outcome && count.is_some() == case.counted && positive && pin.iter().all(known)
}

/// `cases` lends each case that the Quint record `record` names, once, at its first place: its
/// tests, then the test of each control. A case is taken by its name as the record writes it,
/// whether or not that name reads as a text of the language, so one such name hides no other
/// case.
pub(super) fn cases(record: &Object) -> Vec<&Text> {
    let listed = |name: &str| match record.get(name) {
        Some(Value::Array(listed)) => listed.as_slice(),
        _ => &[],
    };
    let controls = listed("controls")
        .iter()
        .filter_map(|control| match control {
            Value::Object(control) => control.get("test"),
            _ => None,
        });
    let mut taken = std::collections::HashSet::new();
    let named = listed("tests").iter().chain(controls);
    let named = named.filter_map(|case| match case {
        Value::String(case) => Some(case),
        _ => None,
    });
    named.filter(|case| taken.insert(*case)).collect()
}

/// One compared item: a value of the entry or of its registries as bytes, or the file at a path,
/// which the comparison reads on both sides when it reaches the item.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Item {
    Bytes(Option<Vec<u8>>),
    File(String),
}

/// The items of one entry on one side, each under the name a refusal gives it. An item stands
/// behind the item its presence depends on, so two lists differ first at a pair of one name; a
/// row's own members stand in the order of their names, so two rows differ first at a member
/// both hold or at the lesser name, which one of them holds alone.
pub(super) type Items = Vec<(String, Item)>;

fn shown(value: Option<&Value>) -> Item {
    Item::Bytes(value.map(|value| json::line_sorted(value).into_bytes()))
}

/// `member_item` is the member `name` of `entry` as an item, under the name `its <name>`.
pub(super) fn member_item(entry: &Object, name: &str) -> (String, Item) {
    (format!("its {name}"), shown(entry.get(name)))
}

/// `stated` is a member that states a held property, as an item: its value, and `null` where
/// the property holds no such member. A ledger that writes the `null` out and one that leaves
/// the member out therefore hold one item, and any other value differs from both.
fn stated(held: Option<&Value>) -> Item {
    shown(Some(held.unwrap_or(&Value::Null)))
}

/// `rest_items` is each member of `row` but its `status` as an item under the name `its
/// <name>`, in the order of the names: a row whole without its status, where neither the order
/// of its keys nor white space counts. A member is compared under its exact name: the item's
/// bytes are the count of the name's bytes, the name as the row writes it and the value's text,
/// so two members whose names a refusal shows alike, as a name with an unpaired surrogate and
/// one with the characters of its escape, are two items. The shown name is the label of a
/// refusal alone.
pub(super) fn rest_items(row: &Object) -> Items {
    let mut rest: Vec<_> = row.iter().collect();
    rest.retain(|(name, _)| name.to_str() != Some("status"));
    rest.sort_by(|(left, _), (right, _)| left.cmp(right));
    let item = |(name, value): &(Text, Value)| {
        let exact = name.as_bytes();
        let mut bytes = format!("{}:", exact.len()).into_bytes();
        bytes.extend_from_slice(exact);
        bytes.extend_from_slice(json::line_sorted(value).as_bytes());
        (format!("its {name}"), Item::Bytes(Some(bytes)))
    };
    rest.into_iter().map(item).collect()
}

/// The name of the item that holds the record an entry links: a row's by its judge, and a
/// property's by its `intent.ref`.
pub(super) const LINKED: &str = "the obligation record";

/// `record_items` adds the record `id` names in the side's catalog, whole, under `name`, and
/// for a Quint record the expected outcome and the block of each of its [`cases`] that `seen`
/// does not hold yet, which it adds to `seen`. The record's own item holds every place a case
/// is named at, so a case named again adds no item, in this record or in a later one of the
/// entry whose items share `seen`: the items of a case stand once at the first record that
/// cites it, where a change of its outcome or of its block differs. The first occurrence of a
/// case in the TLC lane contributes its expected outcome. A long-run record brings one item
/// more, what the lane's inventory declares of its [`cases`], by [`Registered::qualified`], and a
/// Kani record one, what the lane's declaration holds of them, by [`Registered::harnesses`].
pub(super) fn record_items<'s>(
    side: &'s Registered,
    id: Option<&str>,
    name: &str,
    seen: &mut HashSet<(&'static str, &'s Text)>,
    items: &mut Items,
) -> Result<(), Fault> {
    let record = match id {
        Some(id) => side.record(id)?,
        None => None,
    };
    items.push((name.to_owned(), shown(record)));
    let Some(Value::Object(record)) = record else {
        return Ok(());
    };
    let job = text(record, "job");
    if job == Some(LONG_RUN) {
        let lane = side.qualified(&cases(record))?;
        let item = format!("the qualified rows of {name}");
        items.push((item, shown(lane.as_ref())));
    }
    if job == Some(KANI) {
        let declared = side.harnesses(&cases(record))?;
        let item = format!("the declared harnesses of {name}");
        items.push((item, shown(declared.as_ref())));
    }
    let Some(job) = [QUINT, TLC].into_iter().find(|lane| job == Some(*lane)) else {
        return Ok(());
    };
    for case in cases(record)
        .into_iter()
        .filter(|case| seen.insert((job, *case)))
    {
        let name = format!("the expected outcome of the case {case}");
        items.push((name, shown(side.outcome(job, case)?)));
        if job == QUINT {
            items.push((format!("the block of the case {case}"), side.block(case)?));
        }
    }
    Ok(())
}

/// `row_items` is the items of a row's links: the record its judge names, none for a selection
/// of exact tests, and, for a Quint record, the expected outcome and the block of each case it
/// names; and behind them the same of each record its `assumptions` name, by [`assumed`], each
/// under the name `the assumed record <id>`, the id quoted. A record that the member names
/// again is taken once, at its first place, so a side's items grow with the records a row
/// assumes and not with the member's length: the member itself is compared whole among the
/// row's own members, by [`rest_items`], where its order and each repetition count. A case
/// that several of the row's records cite is taken once as well, at the first of them. A row
/// whose `assumptions` are no list of texts adds none: the head's own rule refuses it.
pub(super) fn row_items(side: &Registered, row: &Object) -> Result<Items, Fault> {
    let mut items = Vec::new();
    let named = judge(row).and_then(|named| named.record());
    let mut seen = HashSet::new();
    record_items(side, named, LINKED, &mut seen, &mut items)?;
    let mut taken = HashSet::new();
    let assumed = assumed(row).unwrap_or_default();
    for id in assumed.into_iter().filter(|id| taken.insert(*id)) {
        let name = format!("the assumed record {}", quoted(id));
        record_items(side, Some(id), &name, &mut seen, &mut items)?;
    }
    Ok(items)
}

/// `property_items` is what the rule compares of a held property of `ledger`: its `intent.ref`,
/// `name` and `target`, the four members that state what its check is about, `text`, `form`,
/// `intent.kind` and `statement`, each by [`stated`], the target's `artifact`, `bounds` and
/// `paths`, the record it names with
/// the expected outcome and the block of each of that record's cases, and the file at each of
/// the target's paths where those are an array of texts. The cases are counted for the property
/// alone, whatever a row of the same side holds. The comparison at the commit a `check` names
/// and the comparison with the merge base both take a property's items from here, so each item
/// held here is compared at both.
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
    let kind = match property.get("intent") {
        Some(Value::Object(intent)) => intent.get("kind"),
        _ => None,
    };
    for (name, held) in [
        ("text", property.get("text")),
        ("form", property.get("form")),
        ("intent.kind", kind),
        ("statement", property.get("statement")),
    ] {
        items.push((format!("its {name}"), stated(held)));
    }
    let target = text(property, "target").and_then(|id| entry(ledger, "targets", id));
    for name in ["artifact", "bounds", "paths"] {
        let held = target.and_then(|target| target.get(name));
        items.push((format!("its target's {name}"), shown(held)));
    }
    record_items(
        side,
        linked(property),
        LINKED,
        &mut HashSet::new(),
        &mut items,
    )?;
    for path in texts(target.and_then(|target| target.get("paths"))).unwrap_or_default() {
        items.push((format!("the file {path}"), Item::File(path.to_owned())));
    }
    Ok(items)
}

/// `differing` names the first item of `left` that `right` holds otherwise at its place, the
/// lesser of two names that stand at one place, or the first item that one of the two holds past
/// the other's end. `same` tells whether the file at a
/// path is the same on both sides; it is asked for a pair of file items alone, when the
/// comparison reaches the pair, so no file behind a differing item is read.
///
/// # Errors
///
/// `differing` returns the fault of `same`.
pub(super) fn differing<'a>(
    left: &'a Items,
    right: &'a Items,
    mut same: impl FnMut(&str) -> Result<bool, Fault>,
) -> Result<Option<&'a str>, Fault> {
    for at in 0..left.len().max(right.len()) {
        let (Some((name, was)), Some((other, is))) = (left.get(at), right.get(at)) else {
            let found = left.get(at).or(right.get(at));
            return Ok(found.map(|(name, _)| name.as_str()));
        };
        let equal = name == other
            && match (was, is) {
                (Item::File(was), Item::File(is)) => was == is && same(was)?,
                (was, is) => was == is,
            };
        if !equal {
            return Ok(Some(name.min(other)));
        }
    }
    Ok(None)
}
