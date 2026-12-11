//! The control ratchet: a catalog record that names no control states its reason in `no_control`
//! or stands on the list of records admitted with no control, and each entry of that list names a
//! record that has no control and states no reason. [`ratchet_judgment`] reads the list once and
//! judges the records that [`check_shape`] admits.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::fault::Fault;
use super::records::records_of;
use super::report::Refusal;
use super::shapes::check_shape;
use super::shared::{nonblank, read_json, spelled};
use crate::json::{Object, Text, Value};
use crate::text::text;

const CODE: &str = "control-ratchet";

fn has_control(record: &Object) -> bool {
    matches!(record.get("controls"), Some(Value::Array(controls)) if !controls.is_empty())
}

/// `ratchet_judgment` returns the refusals of the list at `path` against `catalog`, each under the
/// code `control-ratchet` with a record's id or null, and the count of the list's entries. `fuzz`
/// names the lanes [`check_shape`] takes. Each reason that names the list uses the file name from
/// `spelled(path)`, or empty text if that path has no file name.
///
/// A list that is no array of texts is one refusal under null, with the count 0 and no further
/// judgment. A list whose texts do not strictly ascend in [`Text`] order is one refusal under null.
/// `ratchet_judgment` checks the records [`check_shape`] admits in catalog order, keeping a later
/// record of one id at the earlier one's place. It refuses a record with `no_control` beside a
/// control, a record with a `no_control` that fails [`nonblank`], and a record with neither a
/// control, a `no_control` nor an entry. `ratchet_judgment` then checks entries in list order. It
/// refuses an entry that matches the text id of no object record of the catalog, and an entry
/// whose admitted record has a control or a nonblank `no_control`.
///
/// # Errors
///
/// `ratchet_judgment` propagates a [`Fault`] from [`read_json`] for `path` and, if the file
/// contains an array of texts, a [`Fault`] from [`records_of`] for `catalog`.
pub fn ratchet_judgment(
    catalog: &Value,
    path: &Path,
    fuzz: &[Text],
) -> Result<(Vec<Refusal>, usize), Fault> {
    let listed = read_json(path)?;
    let file = spelled(path)
        .file_name()
        .map(Text::from_os)
        .unwrap_or_default();
    let mut refusals = Vec::new();
    let mut refuse = |record: Option<&Text>, reason: Text| {
        refusals.push(Refusal {
            code: CODE,
            record: record.map_or(Value::Null, |id| Value::String(id.clone())),
            reason,
        });
    };
    let names: Option<Vec<&Text>> = match &listed {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(name) => Some(name),
                _ => None,
            })
            .collect(),
        _ => None,
    };
    let Some(names) = names else {
        refuse(None, text!(file, " is no list of record ids"));
        return Ok((refusals, 0));
    };
    if !names.is_sorted_by(|earlier, later| earlier < later) {
        refuse(
            None,
            text!(file, " is no sorted list of distinct record ids"),
        );
    }
    let entries: HashSet<&Text> = names.iter().copied().collect();
    let (mut named, mut places) = (HashSet::new(), HashMap::new());
    let records = records_of(catalog)?;
    let mut admitted: Vec<(&Text, &Object)> = Vec::new();
    for record in records.iter() {
        let Value::Object(members) = record else {
            continue;
        };
        let Some(Value::String(id)) = members.get("id") else {
            continue;
        };
        named.insert(id);
        if check_shape(record, fuzz).is_none() {
            match places.get(id) {
                Some(&at) => admitted[at] = (id, members),
                None => {
                    places.insert(id, admitted.len());
                    admitted.push((id, members));
                }
            }
        }
    }
    for &(id, record) in &admitted {
        match record.get("no_control") {
            Some(_) if has_control(record) => refuse(
                Some(id),
                "the record has a control: remove its no_control member".into(),
            ),
            Some(reason) if !nonblank(reason) => refuse(
                Some(id),
                "no_control must state the reason the record has no control".into(),
            ),
            None if !has_control(record) && !entries.contains(id) => refuse(
                Some(id),
                text!(
                    "has no control, no no_control reason and no entry on ",
                    file,
                    ": add a control, or record the reason it has none in no_control"
                ),
            ),
            _ => {}
        }
    }
    for &name in &names {
        match places.get(name).map(|&at| admitted[at].1) {
            None if !named.contains(name) => refuse(
                Some(name),
                text!(
                    "the ",
                    file,
                    " entry names no catalog record: remove the entry"
                ),
            ),
            None => {}
            Some(record) if has_control(record) => refuse(
                Some(name),
                text!("the record has a control: remove its entry from ", file),
            ),
            Some(record) if record.get("no_control").is_some_and(nonblank) => refuse(
                Some(name),
                text!(
                    "the record carries a no_control reason: remove its entry from ",
                    file
                ),
            ),
            Some(_) => {}
        }
    }
    Ok((refusals, names.len()))
}
