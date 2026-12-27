//! [`intake_judgment`] reads the register through [`register_rows`] and gives every gap of a row
//! or an exclusion file the code `intake` and the file's name. It asks its [`Lookups`] whether a
//! text is a rule text or a history name and for the gap of a model's property and of a
//! regression's test, and calls each lookup only for a row that reaches it.

use std::collections::HashSet;
use std::path::Path;

use super::fault::Fault;
use super::records::records_of;
use super::register::{Files, register_rows};
use super::report::Refusal;
use super::rows::{
    Target, cause_gaps, cited_sources, covered_ids, disagreement_gaps, exclusion_gaps,
    regression_target, repeats, site_gaps, tally_gaps,
};
use super::shapes::check_shape;
use super::shared::nonblank;
use crate::json::{Integer, Object, Text, Value};
use crate::python;
use crate::text::text;

const CODE: &str = "intake";
const INTAKE_KINDS: [&str; 4] = ["escape", "incident", "contract-change", "disagreement"];
const ESCAPE_CLASSES: [&str; 2] = ["safety bug", "correctness bug"];
const AGREED_PLACES: [&str; 6] = [
    "obligation",
    "rule",
    "spec",
    "documentation",
    "model",
    "pull-request",
];
const ACTION_PLACES: [&str; 3] = ["obligation", "rule", "model"];
const CATCH_FIELDS: [&str; 3] = ["history", "rule", "tally"];
pub(super) const FIX_STATES: [&str; 2] = ["merged", "not-delivered"];

/// The member that held a fix's pull request number. A row that still holds it is refused, so a
/// row written to the earlier form does not pass with the number in it.
pub(super) const RETIRED_FIX_MEMBER: &str = "pull_request";

/// `Lookups` answers the questions of [`intake_judgment`] that need the checkout's sources. Each
/// method returns a [`Fault`] when a source it needs cannot be read, and `intake_judgment` returns
/// that fault.
pub trait Lookups {
    /// `is_rule_text` returns whether `text` is a rule text of `narrate/rules.rs`.
    fn is_rule_text(&mut self, text: &Text) -> Result<bool, Fault>;
    /// `is_history_name` returns whether `name` is a quoted history name of the history sources.
    fn is_history_name(&mut self, name: &Text) -> Result<bool, Fault>;
    /// `model_gap` returns the sentence that says why `name` is no property the runner checks
    /// for the model file `model`, or `None` for such a property. `model` is the row's `model`
    /// member, or null for a row with none.
    fn model_gap(&mut self, model: &Value, name: &Text) -> Result<Option<Text>, Fault>;
    /// `regression_gap` returns the sentence that says why `test` names no `#[test]` function of
    /// the regression file of `target`, or `None` for such a test.
    fn regression_gap(&mut self, target: &Target, test: &Value) -> Result<Option<Text>, Fault>;
}

struct Judge<'a> {
    top: &'a Path,
    records: HashSet<&'a Text>,
    lookups: &'a mut dyn Lookups,
}

fn shown(value: Option<&Value>) -> String {
    python::repr_3_9(value.unwrap_or(&Value::Null))
}

fn word_of<'a>(value: Option<&'a Value>, words: &[&str]) -> Option<&'a Text> {
    match value {
        Some(Value::String(text)) if words.iter().any(|word| *text == *word) => Some(text),
        _ => None,
    }
}

fn filled(value: Option<&Value>) -> Option<&Text> {
    match value {
        Some(Value::String(text)) if value.is_some_and(nonblank) => Some(text),
        _ => None,
    }
}

fn same(left: Option<&Value>, right: Option<&Value>) -> bool {
    python::equal(left.unwrap_or(&Value::Null), right.unwrap_or(&Value::Null))
}

fn lacking(prefix: &str, fields: &[&str], holder: &Object) -> Vec<Text> {
    fields
        .iter()
        .filter(|field| holder.get(field).is_none())
        .map(|field| text!(prefix, *field))
        .collect()
}

impl Judge<'_> {
    fn place_gap(
        &mut self,
        place: &Text,
        reference: &Text,
        model: Option<&Value>,
    ) -> Result<Option<Text>, Fault> {
        let quoted = shown(Some(&Value::String(reference.clone())));
        if *place == "obligation" && !self.records.contains(reference) {
            return Ok(Some(text!(
                quoted,
                " is no record id of verification/obligations.json"
            )));
        }
        if *place == "rule" && !self.lookups.is_rule_text(reference)? {
            return Ok(Some(text!(quoted, " is no rule text of narrate/rules.rs")));
        }
        if *place == "model" {
            return self
                .lookups
                .model_gap(model.unwrap_or(&Value::Null), reference);
        }
        Ok(None)
    }

    fn property_gaps(&mut self, agreed: &Value) -> Result<Vec<Text>, Fault> {
        let stated = match agreed {
            Value::Object(agreed) => word_of(agreed.get("place"), &AGREED_PLACES)
                .zip(filled(agreed.get("text")))
                .zip(filled(agreed.get("pointer")))
                .map(|((place, text), pointer)| (place, text, pointer, agreed.get("model"))),
            _ => None,
        };
        let Some((place, text, pointer, model)) = stated else {
            return Ok(vec![text!(
                "property needs its text, a pointer and a place among ",
                AGREED_PLACES.join(", ")
            )]);
        };
        let gap = if *place == "rule" {
            self.place_gap(place, text, None)?
        } else {
            self.place_gap(place, pointer, model)?
        };
        Ok(gap.map(|gap| text!("property ", gap)).into_iter().collect())
    }

    fn action_gaps(&mut self, action: Option<&Value>) -> Result<Vec<Text>, Fault> {
        let Some(Value::Object(action)) = action else {
            return Ok(vec!["lacks property_action".into()]);
        };
        if word_of(action.get("action"), &["none"]).is_some() {
            return Ok(match filled(action.get("reason")) {
                Some(_) => Vec::new(),
                None => vec!["property_action none needs a reason".into()],
            });
        }
        let added = word_of(action.get("action"), &["added"])
            .and(word_of(action.get("place"), &ACTION_PLACES))
            .zip(filled(action.get("reference")));
        let Some((place, reference)) = added else {
            return Ok(vec![text!(
                "property_action is neither none with a reason nor added with a reference and a place among ",
                ACTION_PLACES.join(", ")
            )]);
        };
        let gap = self.place_gap(place, reference, action.get("model"))?;
        Ok(gap
            .map(|gap| text!("property_action added ", gap))
            .into_iter()
            .collect())
    }

    fn fix_gaps(&mut self, fix: &Value) -> Result<Vec<Text>, Fault> {
        let stated = match fix {
            Value::Object(fix) => word_of(fix.get("state"), &FIX_STATES).map(|state| (fix, state)),
            _ => None,
        };
        let Some((fix, _)) = stated else {
            return Ok(vec![text!(
                "fix needs a state among ",
                FIX_STATES.join(", ")
            )]);
        };
        let mut gaps: Vec<Text> = Vec::new();
        if fix.get(RETIRED_FIX_MEMBER).is_some() {
            gaps.push(text!(
                "fix holds ",
                RETIRED_FIX_MEMBER,
                ", a member no fix carries: the state alone says whether the fix merged"
            ));
        }
        let Some(regression) = fix.get("regression") else {
            return Ok(gaps);
        };
        let (tests, path) = match regression {
            Value::Object(regression) => (regression.get("tests"), regression.get("path")),
            _ => (None, None),
        };
        let Some(Value::Array(tests)) = tests.filter(|tests| python::truthy(tests)) else {
            gaps.push("fix.regression needs a path and its tests".into());
            return Ok(gaps);
        };
        let Some(target) = regression_target(self.top, path.unwrap_or(&Value::Null))? else {
            gaps.push(text!(
                "fix.regression ",
                shown(path),
                " is no Rust source of a crate's src or tests"
            ));
            return Ok(gaps);
        };
        for test in repeats(tests) {
            let test = shown(Some(&Value::String(test.clone())));
            gaps.push(text!(
                "fix.regression lists the test ",
                test,
                " more than once"
            ));
        }
        let mut seen = HashSet::new();
        for test in tests {
            if let Some(gap) = self.lookups.regression_gap(&target, test)?
                && seen.insert(gap.clone())
            {
                gaps.push(gap);
            }
        }
        Ok(gaps)
    }

    fn history_gap(&mut self, label: &str, history: &Value) -> Result<Option<Text>, Fault> {
        let named = match filled(Some(history)) {
            Some(name) => self.lookups.is_history_name(name)?,
            None => false,
        };
        Ok((!named).then(|| {
            text!(
                label,
                " ",
                shown(Some(history)),
                " is no quoted history name in the history sources"
            )
        }))
    }

    fn catch_gaps(&mut self, caught: &Value) -> Result<Vec<Text>, Fault> {
        let empty = Object::new();
        let caught = match caught {
            Value::Object(caught) => caught,
            _ => &empty,
        };
        let mut gaps = lacking("catch lacks ", &CATCH_FIELDS, caught);
        for field in ["history", "control"] {
            if let Some(history) = caught.get(field) {
                gaps.extend(self.history_gap(&format!("catch.{field}"), history)?);
            }
        }
        let control = caught.get("control");
        if filled(control).is_some() && same(control, caught.get("history")) {
            gaps.push(text!(
                "catch.control ",
                shown(control),
                " repeats catch.history"
            ));
        }
        if let Some(rule) = caught.get("rule") {
            let listed = match filled(Some(rule)) {
                Some(rule) => self.lookups.is_rule_text(rule)?,
                None => false,
            };
            if !listed {
                gaps.push(text!(
                    "catch.rule ",
                    shown(Some(rule)),
                    " is no rule text of narrate/rules.rs"
                ));
            }
        }
        gaps.extend(tally_gaps(caught, "catch"));
        if let Some(Value::Object(tally)) = caught.get("tally")
            && filled(control).is_some()
            && !tally.is_empty()
        {
            let controls = match tally.get("controls") {
                Some(Value::Array(controls)) => controls.iter().collect(),
                _ => Vec::new(),
            };
            let history = vec![tally.get("history").unwrap_or(&Value::Null)];
            for (field, entries) in [("history", history), ("control", controls)] {
                let wanted = caught.get(field);
                let tallied = entries.iter().any(|entry| {
                    matches!(entry, Value::Object(entry)
                        if same(entry.get("name"), wanted)
                            && entry.get("runs").is_some()
                            && entry.get("missed").is_some())
                });
                if !tallied {
                    gaps.push(text!(
                        "catch.tally holds no entry named for catch.",
                        field,
                        " ",
                        shown(wanted),
                        " with its own runs and missed: a catch with a control tallies its history under history and each control in controls"
                    ));
                }
            }
        }
        if caught.get("site").is_some_and(|site| !nonblank(site)) {
            gaps.push("catch.site is no nonblank text".into());
        }
        let Some(also) = caught.get("also") else {
            return Ok(gaps);
        };
        if caught.get("site").is_none() {
            gaps.push("catch lacks site: a catch with further histories names its own site".into());
        }
        let Some(Value::Array(also)) = Some(also).filter(|also| python::truthy(also)) else {
            gaps.push("catch.also is no nonempty list".into());
            return Ok(gaps);
        };
        let null = Value::Null;
        let mut named = vec![
            caught.get("history").unwrap_or(&null),
            control.unwrap_or(&null),
        ];
        for (at, entry) in also.iter().enumerate() {
            let label = format!("catch.also[{at}]");
            let Value::Object(entry) = entry else {
                gaps.push(text!(label, " is no object"));
                continue;
            };
            gaps.extend(lacking(
                &format!("{label} lacks "),
                &["history", "site", "tally"],
                entry,
            ));
            if let Some(history) = entry.get("history") {
                match self.history_gap(&format!("{label}.history"), history)? {
                    Some(gap) => gaps.push(gap),
                    None if named.iter().any(|other| python::equal(other, history)) => {
                        gaps.push(text!(
                            label,
                            ".history ",
                            shown(Some(history)),
                            " repeats a history of the catch"
                        ));
                    }
                    None => {}
                }
                named.push(history);
            }
            if entry.get("site").is_some_and(|site| !nonblank(site)) {
                gaps.push(text!(label, ".site is no nonblank text"));
            }
            gaps.extend(tally_gaps(entry, &label));
        }
        Ok(gaps)
    }

    fn escape_gaps(
        &mut self,
        name: &Text,
        row: &Object,
        exclusions: &Files,
    ) -> Result<(Vec<Text>, Option<Vec<&'static str>>), Fault> {
        let mut gaps = lacking("lacks ", &["class", "property", "site", "fix"], row);
        if let Some(class) = row.get("class")
            && word_of(Some(class), &ESCAPE_CLASSES).is_none()
        {
            gaps.push(text!(
                "class ",
                shown(Some(class)),
                " is none of ",
                ESCAPE_CLASSES.join(", ")
            ));
        }
        if let Some(agreed) = row.get("property") {
            gaps.extend(self.property_gaps(agreed)?);
        }
        if let Some(site) = row.get("site") {
            gaps.extend(site_gaps(self.top, site, row));
        }
        if let Some(fix) = row.get("fix") {
            gaps.extend(self.fix_gaps(fix)?);
        }
        let mut lacks = Vec::new();
        if let Some(cause) = row.get("cause") {
            let causes = cause_gaps(cause, row);
            if !causes.is_empty() {
                lacks.push("evidence");
            }
            gaps.extend(causes);
        } else {
            for field in ["evidence", "catch", "exclusion"] {
                if row.get(field).is_some() {
                    gaps.push(text!("holds ", field, " and no cause"));
                }
            }
            lacks.extend(["cause", "evidence"]);
        }
        if let Some(caught) = row.get("catch") {
            gaps.extend(self.catch_gaps(caught)?);
        }
        if let Some(named) = row.get("exclusion") {
            let exclusion = match named {
                Value::String(named) => exclusions.get(named).map(|file| (named, file)),
                _ => None,
            };
            let own = Value::String(name.clone());
            match exclusion {
                None => gaps.push(text!(
                    "exclusion ",
                    shown(Some(named)),
                    " names no file under verification/intake/exclusions/"
                )),
                Some((named, file))
                    if !covered_ids(file)
                        .iter()
                        .any(|covered| python::equal(covered, &own)) =>
                {
                    gaps.push(text!("exclusion ", named, " does not cover ", name));
                }
                Some(_) => {}
            }
        }
        let closed = row.get("catch").is_some() || row.get("exclusion").is_some();
        Ok((
            gaps,
            (!closed).then(|| {
                lacks.push("catch or exclusion");
                lacks
            }),
        ))
    }
}

fn listed(id: &Text, name: &str, items: Vec<Value>) -> Value {
    let mut row = Object::new();
    row.insert("id", Value::String(id.clone()));
    row.insert(name, Value::Array(items));
    Value::Object(row)
}

/// `intake_judgment` returns the refusals of the register `directory`, each with code `intake`,
/// and the report members `intake`, `open_escapes`, `open_disagreements` and `open_exclusions`.
/// `intake_judgment` reports [`register_rows`] refusals first, then checks each row in register
/// order for an `id` other than the file's stem, a `kind` outside the four kinds, which ends the
/// row, and the gaps of its kind. After checking the rows, `intake_judgment` reports each
/// exclusion file's [`exclusion_gaps`] under `exclusions/<stem>`. `top` is the checkout's top for
/// a site's and a regression's path, and `fuzz` names the lanes [`check_shape`] takes: a place
/// `obligation` resolves against the ids of the records of `catalog` that [`check_shape`] admits.
///
/// `intake` counts the rows of each kind and the exclusion files. `open_escapes` lists each escape
/// row with neither `catch` nor `exclusion`, with what it lacks. `open_disagreements` lists each
/// disagreement row with no `holds`, with the sources [`cited_sources`] accepts or an empty list.
/// `open_exclusions` lists each exclusion file with no `approval`, with its count of distinct
/// covered texts.
///
/// # Errors
///
/// `intake_judgment` propagates a [`Fault`] from [`register_rows`], from [`records_of`] for
/// `catalog`, from [`regression_target`] and from `lookups`.
pub fn intake_judgment(
    top: &Path,
    catalog: &Value,
    directory: &Path,
    fuzz: &[Text],
    lookups: &mut dyn Lookups,
) -> Result<(Vec<Refusal>, Object, Files), Fault> {
    let mut refusals = Vec::new();
    let mut refuse = |record: Text, reason: Text| {
        refusals.push(Refusal {
            code: CODE,
            record: Value::String(record),
            reason,
        });
    };
    let (rows, exclusions) = register_rows(directory, &mut refuse)?;
    let catalog_records = records_of(catalog)?;
    let records = catalog_records
        .iter()
        .filter(|record| check_shape(record, fuzz).is_none())
        .filter_map(|record| match record {
            Value::Object(record) => match record.get("id") {
                Some(Value::String(id)) => Some(id),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let mut judge = Judge {
        top,
        records,
        lookups,
    };
    let mut kinds = [0usize; INTAKE_KINDS.len()];
    let (mut escapes, mut disagreements, mut unapproved) = (Vec::new(), Vec::new(), Vec::new());
    let mut admitted = Vec::new();
    for (name, row) in rows.iter() {
        let named = same(row.get("id"), Some(&Value::String(name.clone())));
        if !named {
            let id = shown(row.get("id"));
            refuse(
                name.clone(),
                text!("id ", id, " differs from its file name"),
            );
        }
        let kind = INTAKE_KINDS
            .iter()
            .position(|kind| word_of(row.get("kind"), &[kind]).is_some());
        let Some(kind) = kind else {
            refuse(
                name.clone(),
                text!(
                    "kind ",
                    shown(row.get("kind")),
                    " is none of ",
                    INTAKE_KINDS.join(", ")
                ),
            );
            continue;
        };
        kinds[kind] += 1;
        let gaps = match INTAKE_KINDS[kind] {
            "escape" => {
                let (gaps, lacks) = judge.escape_gaps(name, row, &exclusions)?;
                if let Some(lacks) = lacks {
                    let lacks = lacks.into_iter().map(|word| Value::String(word.into()));
                    escapes.push(listed(name, "lacks", lacks.collect()));
                }
                gaps
            }
            "disagreement" => {
                if row.get("holds").is_none() {
                    let sources = cited_sources(row).unwrap_or_default().to_vec();
                    disagreements.push(listed(name, "sources", sources));
                }
                disagreement_gaps(row)
            }
            "contract-change" => {
                let mut gaps = judge.action_gaps(row.get("property_action"))?;
                match row.get("changed") {
                    None => gaps.push("lacks changed".into()),
                    Some(changed) if !nonblank(changed) => {
                        gaps.push("changed is no nonblank text".into());
                    }
                    Some(_) => {}
                }
                gaps
            }
            _ => judge.action_gaps(row.get("property_action"))?,
        };
        if named && gaps.is_empty() {
            admitted.push((name.clone(), row.clone()));
        }
        for gap in gaps {
            refuse(name.clone(), gap);
        }
    }
    for (name, exclusion) in exclusions.iter() {
        for gap in exclusion_gaps(name, exclusion, &rows) {
            refuse(text!("exclusions/", name), gap);
        }
        if exclusion.get("approval").is_none() {
            let distinct: HashSet<&Text> = covered_ids(exclusion)
                .iter()
                .filter_map(|escape| match escape {
                    Value::String(escape) => Some(escape),
                    _ => None,
                })
                .collect();
            let mut open = Object::new();
            open.insert("id", Value::String(name.clone()));
            open.insert("covers", Value::Integer(Integer::from(distinct.len())));
            unapproved.push(Value::Object(open));
        }
    }
    let mut counted = Object::new();
    for (kind, count) in INTAKE_KINDS.iter().zip(kinds) {
        counted.insert(*kind, Value::Integer(Integer::from(count)));
    }
    counted.insert("exclusion", Value::Integer(Integer::from(exclusions.len())));
    let mut extra = Object::new();
    extra.insert("intake", Value::Object(counted));
    extra.insert("open_escapes", Value::Array(escapes));
    extra.insert("open_disagreements", Value::Array(disagreements));
    extra.insert("open_exclusions", Value::Array(unapproved));
    drop(refuse);
    Ok((refusals, extra, admitted.into_iter().collect()))
}
