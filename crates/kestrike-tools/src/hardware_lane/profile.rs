//! [`judge_profile`] judges whether a hardware profile's receipts earn credit: it returns the reasons the
//! receipts leave the profile uncredited, in order, and an empty list where the profile credits. It reads
//! its arguments alone.
//!
//! The judgment reads a decoded value by Python's rules: `==` compares integers, floats and booleans by
//! value, a member of a container compares by [`same`], and a set or a key keeps the first of its equal
//! members. Where Python raises on a value, the judgment returns a [`Text`] fault that names the member
//! read and, for a value of the wrong kind, the kind found there; the faults of the rules it calls pass
//! through whole.

use std::sync::LazyLock;

use super::defects::recorded_defects;
use super::order::{judge_order, unmatched_acknowledgements};
use super::record::{member, recorded_row, shaped, stray_untracked};
use super::shape::{self, Fault, kind};
use crate::json::{self, Integer, Object, Value};
use crate::python::{equal, repr, same, str_of, truthy};
use crate::text::{Text, text};

/// The envelope of a lane receipt: `{"version": 1, "section": "hardware"}`.
pub static ENVELOPE: LazyLock<Value> = LazyLock::new(|| {
    let mut envelope = Object::new();
    envelope.insert("version", Value::Integer(Integer::from(1_u64)));
    envelope.insert("section", Value::String(Text::from("hardware")));
    Value::Object(envelope)
});

/// The value of an absent member.
static NULL: Value = Value::Null;

/// The recorded cases of a section that holds no `cases`.
static NO_CASES: Value = Value::Array(Vec::new());

/// The exit status of a case the lane ends with `SIGKILL`.
static KILLED: LazyLock<Value> =
    LazyLock::new(|| Value::Integer(Integer::from_digits(true, "9").expect("9 is digits")));

/// Each role's value with its sections, in the order the roles first appear, under keys that differ by
/// [`same`].
type ByRole<'a> = Vec<(&'a Value, Vec<&'a Object>)>;

fn got<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&NULL)
}

fn is_text(value: &Value, text: &Text) -> bool {
    matches!(value, Value::String(held) if held == text)
}

/// `pairs` writes a list of pairs as Python writes a list of tuples: `[('t::a', 1), (None, None)]`.
fn pairs(items: &[(&Value, &Value)]) -> Text {
    let mut written = Text::from("[");
    for (at, (first, second)) in items.iter().enumerate() {
        if at > 0 {
            written.push_str(", ");
        }
        written.push_str(&text!("(", repr(first), ", ", repr(second), ")").to_string());
    }
    written.push_str("]");
    written
}

/// The items of `value`, each of which must be an object: the fault at `holder` names a value without
/// items, and the fault at `item` names an item that is no object.
fn objects<'a>(value: &'a Value, holder: &str, item: &str) -> Result<Vec<&'a Object>, Text> {
    shape::items(value)
        .map_err(|fault| shaped(holder, &fault))?
        .map(|entry| entry.object().map_err(|fault| shaped(item, &fault)))
        .collect()
}

/// `grouped` groups the `hardware` sections of matching receipts by `role`, using null for a missing
/// role, and adds one reason to `reasons` for each envelope mismatch, missing `hardware` section, or
/// profile mismatch. A receipt matches when its `envelope` equals [`ENVELOPE`] and its section's
/// `profile` equals `profile_name`; the section is read only after the envelope matches.
fn grouped<'a>(
    profile_name: &Text,
    receipts: &'a [Value],
    reasons: &mut Vec<Text>,
) -> Result<ByRole<'a>, Text> {
    let mut by_role: ByRole<'a> = Vec::new();
    for receipt in receipts {
        let receipt = shape::object(receipt).map_err(|fault| shaped("a receipt", &fault))?;
        let section = if equal(got(receipt, "envelope"), &ENVELOPE) {
            match receipt.get("hardware") {
                Some(section) => Some(
                    shape::object(section)
                        .map_err(|fault| shaped("a receipt's `hardware`", &fault))?,
                ),
                None => None,
            }
        } else {
            None
        };
        let Some(section) =
            section.filter(|section| is_text(got(section, "profile"), profile_name))
        else {
            reasons.push(text!("a receipt outside profile ", profile_name));
            continue;
        };
        let role = got(section, "role");
        if matches!(role, Value::Array(_) | Value::Object(_)) {
            return Err(shaped("a section's `role`", &Fault::Hashed(kind(role))));
        }
        match by_role.iter_mut().find(|(key, _)| same(key, role)) {
            Some((_, sections)) => sections.push(section),
            None => by_role.push((role, vec![section])),
        }
    }
    Ok(by_role)
}

/// For role `name` and its single `section`, `judged_role` appends to `reasons`: one reason for an absent
/// or unequal `manifest_sha256`, then the first that holds of an uncredited section, recorded cases other
/// than the declared ones, a modified tree, stray untracked files and the first defect of
/// [`recorded_defects`]. `judged_role` checks that each recorded case is an object before it selects that
/// reason, so a recorded case of the wrong shape is a fault whichever reason holds.
fn judged_role(
    platforms: &Value,
    profile: &Object,
    name: &Text,
    declared: &Value,
    section: &Object,
    manifest_sha256: &Text,
    reasons: &mut Vec<Text>,
) -> Result<(), Text> {
    match section.get("manifest_sha256") {
        None => reasons.push(text!("role ", name, " records no manifest_sha256")),
        Some(recorded) if !is_text(recorded, manifest_sha256) => reasons.push(text!(
            "role ",
            name,
            " ran under manifest_sha256 ",
            repr(recorded),
            ", not the current manifest's ",
            manifest_sha256
        )),
        Some(_) => {}
    }
    let declared = shape::object(declared).map_err(|fault| shaped("a declared role", &fault))?;
    let mut expected = Vec::new();
    for case in objects(
        member(declared, "a declared role", "cases")?,
        "a declared role's `cases`",
        "a declared case",
    )? {
        expected.push((
            member(case, "a declared case", "id")?,
            member(case, "a declared case", "expected")?,
        ));
    }
    let recorded = objects(
        section.get("cases").unwrap_or(&NO_CASES),
        "the receipt's `cases`",
        "a recorded case",
    )?;
    let killed = declared.get("kill").is_some()
        && recorded
            .iter()
            .all(|case| truthy(got(case, "killed")) && equal(got(case, "exit"), &KILLED));
    let count = if killed { "listed" } else { "executed" };
    let ran: Vec<(&Value, &Value)> = recorded
        .iter()
        .map(|case| (got(case, "id"), got(case, count)))
        .collect();
    let counted = recorded.iter().all(|case| {
        let ignored = got(case, "ignored");
        equal(got(case, "listed"), ignored) && equal(ignored, got(case, count))
    });
    let declared_ran = ran.len() == expected.len()
        && ran
            .iter()
            .zip(&expected)
            .all(|((id, ran), (wanted, count))| same(id, wanted) && same(ran, count));
    let first_failure = got(section, "first_failure");
    if !matches!(section.get("credited"), Some(Value::Bool(true)))
        || !matches!(first_failure, Value::Null)
    {
        reasons.push(text!("role ", name, " uncredited: ", str_of(first_failure)));
    } else if !declared_ran || !counted {
        reasons.push(text!(
            "role ",
            name,
            " ran ",
            pairs(&ran),
            ", declared ",
            pairs(&expected)
        ));
    } else if !matches!(section.get("dirty"), Some(Value::Bool(false))) {
        reasons.push(text!("role ", name, " ran from a modified tree"));
    } else {
        let stray = stray_untracked(got(section, "untracked"), got(section, "artifacts"))?;
        if !stray.is_empty() {
            reasons.push(text!(
                "role ",
                name,
                " ran with untracked files ",
                repr(&Value::Array(stray)),
                " outside the artifacts"
            ));
        } else if let Some(defect) = recorded_defects(platforms, profile, declared, section)?
            .into_iter()
            .next()
        {
            reasons.push(text!(
                "role ",
                name,
                " uncredited by its evidence: ",
                defect
            ));
        }
    }
    Ok(())
}

fn distinct_by<'a, T: PartialEq>(sections: &[&'a Object], read: impl Fn(&'a Object) -> T) -> usize {
    let mut seen: Vec<T> = Vec::new();
    for section in sections {
        let value = read(section);
        if !seen.contains(&value) {
            seen.push(value);
        }
    }
    seen.len()
}

/// `shares_one_evidence` holds where every recorded case of `sections` holds an `evidence` object
/// whose `sha256` is one value that is not null, and at least one case stands.
fn shares_one_evidence(sections: &[&Object]) -> Result<bool, Text> {
    let mut digests = Vec::new();
    for section in sections {
        for case in objects(
            section.get("cases").unwrap_or(&NO_CASES),
            "the receipt's `cases`",
            "a recorded case",
        )? {
            digests.push(match case.get("evidence") {
                Some(Value::Object(evidence)) => evidence.get("sha256"),
                _ => None,
            });
        }
    }
    let shared = shape::distinct(digests.iter().copied())
        .map_err(|fault| shaped("a recorded case's evidence `sha256`", &fault))?;
    Ok(shared == 1
        && !digests
            .iter()
            .any(|digest| matches!(digest, None | Some(Value::Null))))
}

/// `other_revisions` returns the reason for `sections` whose distinct `revision` values, an absent one
/// as null, are other than `revision` alone: each written by [`str_of`], sorted by code point.
fn other_revisions(sections: &[&Object], revision: &Text) -> Option<Text> {
    let mut revisions: Vec<&Value> = Vec::new();
    for section in sections {
        let recorded = got(section, "revision");
        if !revisions.iter().any(|kept| same(kept, recorded)) {
            revisions.push(recorded);
        }
    }
    if matches!(revisions.as_slice(), [only] if is_text(only, revision)) {
        return None;
    }
    let mut named: Vec<Text> = revisions.into_iter().map(str_of).collect();
    named.sort();
    let named = Value::Array(named.into_iter().map(Value::String).collect());
    Some(text!(
        "the receipts name revision ",
        repr(&named),
        ", not ",
        revision
    ))
}

/// `judge_profile` returns the reasons `receipts` fail to credit `profile`, named `profile_name`, under
/// `platforms` and `manifest_sha256`. An empty list means the profile earns credit. Supplying `revision`
/// requires the sections of the roles with one receipt, where any stands, to record that revision alone.
///
/// The reasons come in this order: one for each receipt outside the profile, in `receipts` order; one for
/// each undeclared role named by a section, in the order the roles first appear; for each declared role
/// in profile order, either its receipt count (if other than one) or that role's own reasons; the
/// reasons of [`judge_order`] over the sections of the roles with one receipt, in the order the roles
/// first appear; then one each where those sections do not share one evidence digest under a truthy
/// `evidence`, one platform row, one `episode`, one `revision`, the caller's revision, one toolchain,
/// one dependency list and one build environment; then the reasons of [`unmatched_acknowledgements`].
///
/// # Errors
///
/// `judge_profile` returns `Err(Text)` for a non-object receipt; a non-object `hardware` in a receipt
/// whose `envelope` equals [`ENVELOPE`]; a section's `role` that is an array or an object; a non-object
/// profile, or `roles` absent or no object; for a declared role with one receipt, a non-object
/// declaration, `cases` absent or of a kind with no items, a non-object declared case or one without
/// `id` or `expected`, and recorded `cases` of a kind with no items or containing a non-object; under a
/// truthy `evidence`, an evidence digest that is an array or an object; an `episode` or a `revision`
/// that is an array or an object; and each fault of [`stray_untracked`], [`recorded_defects`],
/// [`judge_order`] and [`unmatched_acknowledgements`].
pub fn judge_profile(
    platforms: &Value,
    profile_name: &Text,
    profile: &Value,
    receipts: &[Value],
    manifest_sha256: &Text,
    revision: Option<&Text>,
) -> Result<Vec<Text>, Text> {
    let mut reasons = Vec::new();
    let by_role = grouped(profile_name, receipts, &mut reasons)?;
    let profile = shape::object(profile).map_err(|fault| shaped("the profile", &fault))?;
    let roles = shape::object(member(profile, "the profile", "roles")?)
        .map_err(|fault| shaped("the profile's `roles`", &fault))?;
    for (role, _) in &by_role {
        if !matches!(role, Value::String(name) if roles.get_text(name).is_some()) {
            reasons.push(text!("role ", str_of(role), " is not declared"));
        }
    }
    for (name, declared) in roles.iter() {
        let found = by_role
            .iter()
            .find(|(key, _)| is_text(key, name))
            .map_or(&[][..], |(_, sections)| sections.as_slice());
        match found {
            [section] => judged_role(
                platforms,
                profile,
                name,
                declared,
                section,
                manifest_sha256,
                &mut reasons,
            )?,
            _ => reasons.push(text!("role ", name, " has ", found.len(), " receipts")),
        }
    }
    let sections: Vec<&Object> = by_role
        .iter()
        .filter_map(|(_, sections)| match sections.as_slice() {
            [section] => Some(*section),
            _ => None,
        })
        .collect();
    reasons.extend(judge_order(profile, &sections)?);
    let evidence = got(profile, "evidence");
    if truthy(evidence) && !shares_one_evidence(&sections)? {
        reasons.push(text!(
            "the roles do not share one ",
            str_of(evidence),
            " evidence file"
        ));
    }
    if distinct_by(&sections, recorded_row) > 1 {
        reasons.push(Text::from("the roles ran under different platform rows"));
    }
    for field in ["episode", "revision"] {
        let distinct = shape::distinct(sections.iter().map(|section| section.get(field)))
            .map_err(|fault| shaped(&format!("a section's `{field}`"), &fault))?;
        if distinct > 1 {
            reasons.push(text!("the roles ran under different ", field, "s"));
        }
    }
    if let Some(revision) = revision
        && !sections.is_empty()
    {
        reasons.extend(other_revisions(&sections, revision));
    }
    let line_of = |key: &'static str, write: fn(&Value) -> String| {
        distinct_by(&sections, move |section| write(got(section, key)))
    };
    if line_of("toolchain", json::line_sorted) > 1 {
        reasons.push(Text::from("the roles ran under different toolchains"));
    }
    if line_of("dependencies", json::line) > 1 {
        reasons.push(Text::from("the roles built different dependencies"));
    }
    if line_of("build_environment", json::line_sorted) > 1 {
        reasons.push(Text::from(
            "the roles built under different build environments",
        ));
    }
    reasons.extend(unmatched_acknowledgements(profile_name, profile, &by_role)?);
    Ok(reasons)
}

#[cfg(test)]
#[path = "profile_tests.rs"]
mod tests;
