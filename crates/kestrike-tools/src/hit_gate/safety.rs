use std::collections::BTreeSet;

use super::positive;
use crate::host_stop::iso_time;
use crate::json::{Object, Value};
use crate::python::{equal, repr};
use crate::text::{Text, text};

static NULL: Value = Value::Null;

/// `safety` must satisfy the JSON reader's nesting limit of [`crate::json::MAX_DEPTH`] levels.
///
/// `safety_gaps` accepts `deadline` as a text `YYYY-MM-DDTHH:MM:SSZ` in ASCII digits that names a
/// UTC calendar second: a year from 0001 to 9999, a month from 01 to 12, a day of that month, an
/// hour to 23, a minute to 59 and a second from 00 to 59. Any other value yields the gap `no budget
/// or UTC deadline`.
#[must_use]
pub fn safety_gaps(safety: &Value, campaign: &Value, bound: &BTreeSet<Text>) -> Vec<Text> {
    let Value::Object(safety) = safety else {
        return vec![Text::from("the campaign records no safety manifest")];
    };
    let mut gaps = Vec::new();
    let key = tag_key(safety, campaign);
    if key.is_none() {
        gaps.push(Text::from(
            "the campaign's dedicated tag must carry the campaign id",
        ));
    }
    let owner = member(safety, "owner");
    if non_empty_text(owner).is_none() {
        gaps.push(Text::from("no ownership guard"));
    }
    let dated = iso_time(member(safety, "deadline"), &Text::new()).is_ok();
    if !positive(member(safety, "budget_usd")) || !dated {
        gaps.push(Text::from("no budget or UTC deadline"));
    }
    if !matches!(member(safety, "teardown_on_failure"), Value::Bool(true)) {
        gaps.push(Text::from("no teardown on failure"));
    }
    let Some(records) = Records::read(safety) else {
        gaps.push(Text::from(
            "no create, teardown, standing or preexisting-resource record of non-empty string ids",
        ));
        return gaps;
    };
    for (id, resource) in &records.resources {
        let tags = match resource.get("tags") {
            Some(Value::Object(tags)) => Some(tags),
            _ => None,
        };
        let guarded = key.is_some_and(|key| {
            let tagged = tags.and_then(|tags| tags.get_text(key)).unwrap_or(&NULL);
            let tag_owner = tags.and_then(|tags| tags.get("owner")).unwrap_or(&NULL);
            equal(tagged, campaign) && equal(tag_owner, owner)
        });
        if !guarded {
            gaps.push(text!(*id, " lacks the campaign tag or the ownership guard"));
        }
    }
    records.id_gaps(bound, &mut gaps);
    let residue = member(safety, "residue");
    if !equal(residue, &Value::Array(Vec::new())) {
        gaps.push(Text::from(format!(
            "residue verification found {}",
            repr(residue)
        )));
    }
    gaps
}

fn tag_key<'a>(safety: &'a Object, campaign: &Value) -> Option<&'a Text> {
    let Value::Object(tag) = member(safety, "tag") else {
        return None;
    };
    let key = non_empty_text(member(tag, "key"))?;
    (non_empty_text(campaign).is_some() && equal(member(tag, "value"), campaign)).then_some(key)
}

fn member<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&NULL)
}

struct Records<'a> {
    resources: Vec<(&'a Text, &'a Object)>,
    created: BTreeSet<&'a Text>,
    teardown: BTreeSet<&'a Text>,
    preexisting: BTreeSet<&'a Text>,
    standing: BTreeSet<&'a Text>,
}

impl<'a> Records<'a> {
    fn read(safety: &'a Object) -> Option<Self> {
        let Value::Array(items) = member(safety, "resources") else {
            return None;
        };
        let resources = (items.iter())
            .map(|item| match item {
                Value::Object(resource) => {
                    Some((non_empty_text(member(resource, "id"))?, resource))
                }
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let teardown = ids(member(safety, "teardown"))?;
        let preexisting = ids(member(safety, "preexisting"))?;
        let standing = ids(member(safety, "standing"))?;
        Some(Self {
            created: resources.iter().map(|(id, _)| *id).collect(),
            teardown,
            preexisting,
            standing,
            resources,
        })
    }

    fn id_gaps(&self, bound: &BTreeSet<Text>, gaps: &mut Vec<Text>) {
        let mut push = |gap: String| gaps.push(Text::from(gap));
        let touched: Vec<&Text> = (self.preexisting.iter().copied())
            .filter(|id| {
                self.created.contains(id)
                    || self.teardown.contains(id)
                    || self.standing.contains(id)
                    || bound.contains(*id)
            })
            .collect();
        if !touched.is_empty() {
            push(format!(
                "the campaign touched preexisting resources {}",
                listed(touched)
            ));
        }
        let both: Vec<&Text> = (self.standing.iter().copied())
            .filter(|id| self.created.contains(id) || self.teardown.contains(id))
            .collect();
        if !both.is_empty() {
            push(format!(
                "standing resources {} are also creates or torn down",
                listed(both)
            ));
        }
        let unlisted: Vec<&Text> = bound
            .iter()
            .filter(|id| {
                !self.created.contains(id)
                    && !self.standing.contains(id)
                    && !self.preexisting.contains(id)
            })
            .collect();
        if !unlisted.is_empty() {
            push(format!(
                "the admitted runs bind {}, which the safety manifest lists neither as creates nor as \
                 standing",
                listed(unlisted)
            ));
        }
        if self.teardown != self.created {
            push(format!(
                "teardown {} is not every create {}",
                listed(self.teardown.iter().copied()),
                listed(self.created.iter().copied())
            ));
        }
    }
}

fn non_empty_text(value: &Value) -> Option<&Text> {
    match value {
        Value::String(id) if !id.is_empty() => Some(id),
        _ => None,
    }
}

fn ids(value: &Value) -> Option<BTreeSet<&Text>> {
    let Value::Array(items) = value else {
        return None;
    };
    items.iter().map(non_empty_text).collect()
}

fn listed<'a>(ids: impl IntoIterator<Item = &'a Text>) -> String {
    let written: Vec<String> = ids.into_iter().map(Text::repr).collect();
    format!("[{}]", written.join(", "))
}

#[cfg(test)]
#[path = "safety_tests.rs"]
pub(crate) mod tests;
