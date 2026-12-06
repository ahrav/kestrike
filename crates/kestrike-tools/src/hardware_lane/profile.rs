//! [`judge_profile`] judges whether a hardware profile's receipts earn credit: it returns the reasons the
//! receipts leave the profile uncredited, in order, and an empty list where the profile credits. It reads
//! its arguments alone.
//!
//! The judgment reads a decoded value by Python's rules: `==` compares integers, floats and booleans by
//! value, a member of a container compares by [`same`], and a set or a key keeps the first of its equal
//! members. Where Python raises on a value that [`judge_profile`] reads, the judgment returns a [`Text`]
//! fault that names the member
//! read and, for a value of the wrong kind, the kind found there; the faults of the rules it calls pass
//! through whole. If the summary parser rejects a line before the line where Python raises, the
//! summary is no fault: it holds no passing line, which is an evidence defect of its case. A value nested close to Python's recursion limit can make
//! Python's writer or comparison fail; the judgment handles both operations to the depth of
//! [`json::MAX_DEPTH`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use super::defects::recorded_defects;
use super::order::{judge_order, unmatched_acknowledgements};
use super::record::{keyed, member, recorded_row, shaped, stray_untracked};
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

/// The recorded cases of a section that holds no `cases`.
static NO_CASES: Value = Value::Array(Vec::new());

/// The exit status of a case the lane ends with `SIGKILL`.
static KILLED: LazyLock<Value> =
    LazyLock::new(|| Value::Integer(Integer::from_digits(true, "9").expect("9 is digits")));

/// Each role's value with its sections, in the order the roles first appear, under keys that differ by
/// [`same`].
type ByRole<'a> = Vec<(&'a Value, Vec<&'a Object>)>;

fn got<'a>(object: &'a Object, key: &str) -> &'a Value {
    keyed(Some(object), key)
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
        written.push_text(&text!("(", repr(first), ", ", repr(second), ")"));
    }
    written.push_str("]");
    written
}

fn recorded_cases(section: &Object) -> Result<Vec<&Object>, Text> {
    shape::items(section.get("cases").unwrap_or(&NO_CASES))
        .map_err(|fault| shaped("the receipt's `cases`", &fault))?
        .map(|entry| {
            entry
                .object()
                .map_err(|fault| shaped("a recorded case", &fault))
        })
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
    let mut named: BTreeMap<&'a Text, usize> = BTreeMap::new();
    let mut unnamed: Vec<usize> = Vec::new();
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
        let slot = match role {
            Value::String(name) => *named.entry(name).or_insert_with(|| {
                by_role.push((role, Vec::new()));
                by_role.len() - 1
            }),
            other => {
                let found = unnamed
                    .iter()
                    .copied()
                    .find(|&slot| same(by_role[slot].0, other));
                found.unwrap_or_else(|| {
                    by_role.push((role, Vec::new()));
                    unnamed.push(by_role.len() - 1);
                    by_role.len() - 1
                })
            }
        };
        by_role[slot].1.push(section);
    }
    Ok(by_role)
}

/// For role `name` and its single `section`, `judged_role` appends to `reasons`: one reason for an absent
/// or unequal `manifest_sha256`, then the first that holds of: a `credited` other than `true` or a
/// `first_failure` other than null; a list of each recorded case's id and count unequal to the declared
/// list of ids and expected counts, in length or at any place, or a recorded case whose `listed`,
/// `ignored` and count are not all equal; a `dirty` other than `false`; stray
/// untracked files; and the first defect of [`recorded_defects`]. The count of every recorded case is
/// its `listed` where the declaration holds `kill`, with any value, and every recorded case holds a
/// truthy `killed` and an `exit` equal to -9; otherwise the count is its `executed`.
/// `judged_role` checks that each recorded case is an object before it selects that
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
    let cases = shape::items(member(declared, "a declared role", "cases")?)
        .map_err(|fault| shaped("a declared role's `cases`", &fault))?;
    for case in cases {
        let case = case
            .object()
            .map_err(|fault| shaped("a declared case", &fault))?;
        expected.push((
            member(case, "a declared case", "id")?,
            member(case, "a declared case", "expected")?,
        ));
    }
    let recorded = recorded_cases(section)?;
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
            .all(|((id, ran_count), (wanted, wanted_count))| {
                same(id, wanted) && same(ran_count, wanted_count)
            });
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

fn differ<'a, T: PartialEq>(sections: &[&'a Object], read: impl Fn(&'a Object) -> T) -> bool {
    let mut values = sections.iter().map(|section| read(section));
    values
        .next()
        .is_some_and(|first| values.any(|value| value != first))
}

/// `shares_one_evidence` holds where every recorded case of `sections` holds an `evidence` object
/// whose `sha256` has the same non-null value, and at least one recorded case exists. Digests compare
/// by [`same`], so `1`, `1.0` and `true` are one digest. A digest that is an array or an object is a
/// fault even after an earlier case with a different or missing digest.
fn shares_one_evidence(sections: &[&Object]) -> Result<bool, Text> {
    let mut first: Option<Option<&Value>> = None;
    let mut shared = true;
    for section in sections {
        for case in recorded_cases(section)? {
            let digest = match case.get("evidence") {
                Some(Value::Object(evidence)) => evidence.get("sha256"),
                _ => None,
            };
            if let Some(digest @ (Value::Array(_) | Value::Object(_))) = digest {
                return Err(shaped(
                    "a recorded case's evidence `sha256`",
                    &Fault::Hashed(kind(digest)),
                ));
            }
            match first {
                None => first = Some(digest),
                Some(first) => {
                    shared = shared
                        && first
                            .zip(digest)
                            .is_some_and(|(first, digest)| same(first, digest));
                }
            }
        }
    }
    Ok(shared && matches!(first, Some(Some(first)) if !matches!(first, Value::Null)))
}

/// `split` holds where the `field` values of `sections`, an absent one as null, differ by [`same`], so
/// `1`, `1.0` and `true` are one value. An array or object causes a fault even after `split` finds a
/// different value.
fn split(sections: &[&Object], field: &str) -> Result<bool, Text> {
    let mut first = None;
    let mut split = false;
    for section in sections {
        let value = got(section, field);
        if matches!(value, Value::Array(_) | Value::Object(_)) {
            return Err(shaped(
                &format!("a section's `{field}`"),
                &Fault::Hashed(kind(value)),
            ));
        }
        match first {
            None => first = Some(value),
            Some(first) => split = split || !same(first, value),
        }
    }
    Ok(split)
}

/// `other_revisions` returns the reason for `sections` whose distinct `revision` values, an absent one
/// as null, are other than `revision` alone: each written by [`str_of`], sorted by code point.
fn other_revisions(sections: &[&Object], revision: &Text) -> Option<Text> {
    let mut texts: BTreeSet<&Text> = BTreeSet::new();
    let mut others: Vec<&Value> = Vec::new();
    for section in sections {
        match got(section, "revision") {
            Value::String(recorded) => {
                texts.insert(recorded);
            }
            recorded => {
                if !others.iter().any(|kept| same(kept, recorded)) {
                    others.push(recorded);
                }
            }
        }
    }
    if others.is_empty() && texts.len() == 1 && texts.contains(revision) {
        return None;
    }
    let mut named: Vec<Text> = texts.into_iter().cloned().collect();
    named.extend(others.into_iter().map(str_of));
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
/// The caller passes as `profile` the member `profile_name` of the `profiles` of one manifest that
/// [`super::check_manifest`] accepts, as `platforms` that manifest's `platforms`, and as `manifest_sha256`
/// the SHA-256 of the bytes that manifest was parsed from. `platforms`, `profile` and each receipt are
/// nested at most [`json::MAX_DEPTH`] deep. `judge_profile` compares the recorded `manifest_sha256` of
/// the section of each declared role with one receipt with the caller-supplied digest.
///
/// The reasons come in this order:
///
/// 1. One for each receipt outside the profile, in `receipts` order.
/// 2. One for each undeclared role that a section holds, in the order the roles first appear. The
///    sections without `role` and those with a null `role` are one role, written `None`.
/// 3. For each declared role in profile order: its receipt count if the count differs from one;
///    otherwise one reason for an absent or unequal `manifest_sha256`, then one for the first
///    applicable defect: an uncredited section, other cases or counts than declared, a modified tree,
///    stray untracked files, or the first evidence defect.
/// 4. The reasons of [`judge_order`] over the sections of the roles with one receipt, declared or not,
///    in the order the roles first appear. Items 5 to 8 read the same sections.
/// 5. Under a truthy `evidence`, one reason if there are no recorded cases or any recorded case lacks
///    a non-null evidence digest equal to the others'.
/// 6. One reason each for more than one platform row, `episode` and `revision`. A section's platform
///    row is the string `row` of its object `platform`; the sections without one agree with each other
///    and differ from every named row. An absent `episode` or `revision` reads as null.
/// 7. With `revision` supplied and at least one section, one reason unless the sections' distinct
///    recorded revisions, an absent one as null, are `revision` alone.
/// 8. One reason each for more than one toolchain, dependency list and build environment. Each of the
///    three compares as the JSON text of the section's member, null for an absent member: the
///    toolchain and the build environment with object keys sorted, the dependency list with object
///    keys in document order.
/// 9. The reasons of [`unmatched_acknowledgements`].
///
/// # Errors
///
/// `judge_profile` returns `Err(Text)` for a non-object receipt; a non-object `hardware` in a receipt
/// whose `envelope` equals [`ENVELOPE`]; a `role` that is an array or an object in a section whose
/// receipt holds that envelope and the profile's name; a non-object
/// profile, or `roles` absent or no object; for a declared role with one receipt, a non-object
/// declaration, `cases` absent or of a kind with no items, a non-object declared case or one without
/// `id` or `expected`, and recorded `cases` of a kind with no items or containing a non-object; in the
/// section of a role with one receipt, declared or not: an `episode` or a `revision` that is an array or
/// an object, and under a truthy `evidence` an evidence digest that is an array or an object; and each
/// fault of [`stray_untracked`], [`recorded_defects`], [`judge_order`] and
/// [`unmatched_acknowledgements`].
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
    let declared_names: BTreeSet<&Text> = roles.iter().map(|(name, _)| name).collect();
    let mut found_by_name: BTreeMap<&Text, &[&Object]> = BTreeMap::new();
    for (role, sections) in &by_role {
        match role {
            Value::String(name) => {
                found_by_name.insert(name, sections);
                if !declared_names.contains(name) {
                    reasons.push(text!("role ", name, " is not declared"));
                }
            }
            _ => reasons.push(text!("role ", str_of(role), " is not declared")),
        }
    }
    for (name, declared) in roles.iter() {
        let found = found_by_name.get(name).copied().unwrap_or_default();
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
    if differ(&sections, recorded_row) {
        reasons.push(Text::from("the roles ran under different platform rows"));
    }
    for field in ["episode", "revision"] {
        if split(&sections, field)? {
            reasons.push(text!("the roles ran under different ", field, "s"));
        }
    }
    if let Some(revision) = revision
        && !sections.is_empty()
    {
        reasons.extend(other_revisions(&sections, revision));
    }
    let lines_differ = |key: &'static str, write: fn(&Value) -> String| {
        differ(&sections, move |section| write(got(section, key)))
    };
    if lines_differ("toolchain", json::line_sorted) {
        reasons.push(Text::from("the roles ran under different toolchains"));
    }
    if lines_differ("dependencies", json::line) {
        reasons.push(Text::from("the roles built different dependencies"));
    }
    if lines_differ("build_environment", json::line_sorted) {
        reasons.push(Text::from(
            "the roles built under different build environments",
        ));
    }
    reasons.extend(unmatched_acknowledgements(profile_name, profile, &by_role)?);
    Ok(reasons)
}

/// `profile_lane` is [`judge_profile`] under the revision `revision`, with the arguments of
/// [`crate::hit_gate::Lane`] in their order.
#[cfg(target_os = "linux")]
pub(crate) fn profile_lane(
    platforms: &Value,
    profile_name: &Text,
    profile: &Value,
    receipts: &[Value],
    manifest_sha256: &Text,
    revision: &Text,
) -> Result<Vec<Text>, Text> {
    judge_profile(
        platforms,
        profile_name,
        profile,
        receipts,
        manifest_sha256,
        Some(revision),
    )
}

#[cfg(test)]
#[path = "profile_tests.rs"]
mod tests;
