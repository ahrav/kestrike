//! [`ticket`] renders the result-to-ticket block of a revision contrast's receipt. It requires a
//! bound verdict and a `head` equal to the unpatched candidate the campaign measured, and refuses
//! an unprintable character in any line, since such a character could add a line to the block.

use super::bound::{bound_entries, fault, index, object};
use super::campaign::is_revision;
use super::patterns::COMMIT;
use super::vocabulary::{H, NO_PATCH, PASS, VERDICTS};
use crate::hit_gate::Refusal;
use crate::json::Value;
use crate::python::{format_g, repr};
use crate::text::{Text, text};

const NO_VERDICT: &str = "the receipt holds no revision contrast's bound verdict";

const NO_REVISION: &str =
    "the receipt's comparison names no measured candidate and baseline revision";

const UNPRINTABLE: &str = "a value of the receipt holds a character that is not printable, which \
                           could add a line to the ticket block";

/// `bound_text` returns `absent` for `None` and formats `Some(x)` in the general format with six
/// significant digits.
pub fn bound_text(value: Option<f64>, absent: &str) -> String {
    value.map_or_else(|| absent.to_owned(), format_g)
}

/// `ticket` renders a block whose `Retained receipt SHA-256:` line holds `receipt_sha256` and
/// whose `Gate head:` line holds `head`; the text ends with a line feed. The fault of [`index`],
/// [`row`], [`printed`] or [`listed`] for a missing member or a value of another type returns as
/// it is.
pub fn ticket(receipt: &Value, receipt_sha256: &Text, head: &Text) -> Result<Text, Refusal> {
    let refused = |sentence: &str| Err(Refusal::refused(Text::from(sentence)));
    let section = match receipt {
        Value::Object(fields) => fields.get("comparison"),
        _ => None,
    };
    let Some(section @ Value::Object(comparison)) = section else {
        return refused(NO_VERDICT);
    };
    let Some(result @ Value::Object(fields)) = comparison.get("ticket") else {
        return refused(NO_VERDICT);
    };
    let verdict = match fields.get("verdict") {
        Some(Value::String(verdict)) if VERDICTS.iter().any(|name| verdict == name) => verdict,
        _ => return refused(NO_VERDICT),
    };
    if !COMMIT.fullmatch(head) {
        return Err(Refusal::refused(text!(
            "gate head ",
            head.repr(),
            " is no 40-hex commit"
        )));
    }
    let (Some([commit, patch]), Some([base_commit, base_patch])) = (
        revision(comparison.get("revision")),
        revision(comparison.get("baseline")),
    ) else {
        return refused(NO_REVISION);
    };
    if commit != head || *patch != NO_PATCH {
        return Err(Refusal::refused(text!(
            "gate head ",
            head.clone(),
            " is not the unpatched candidate ",
            commit.clone(),
            " the campaign measured"
        )));
    }
    let target = index(result, "ticket", "target")?;
    let table = bound_entries(index(section, "comparison", "bounds")?)?;
    let mut rows = Vec::new();
    for (key, member) in object(index(result, "ticket", "members")?, "ticket's members")?.iter() {
        rows.push(match table.get_text(key) {
            None | Some(Value::Null) => {
                let judge = if *key == H { "hit gate" } else { "no judge" };
                let verdict = printed(member, "member verdict")?;
                text!(
                    "| ",
                    key.clone(),
                    " | ",
                    judge,
                    " | | | ",
                    verdict.clone(),
                    " |"
                )
            }
            Some(entry) => row(key, entry, member)?,
        });
    }
    let cites = match target {
        Value::Object(_) => {
            let named = |name: &str| {
                printed(index(target, "target", name)?, &format!("target's {name}")).cloned()
            };
            text!(
                "Target: cell ",
                named("cell")?,
                " of campaign artifact ",
                named("campaign_sha256")?,
                " (receipt ",
                named("receipt_sha256")?,
                ")"
            )
        }
        _ => Text::from("Target: no resolved campaign artifact and cell"),
    };
    let merges = if *verdict == PASS { "yes" } else { "no" };
    let mut lines = vec![
        cites,
        text!("Bound verdict: ", verdict.clone()),
        text!("Merges as a performance change: ", merges),
        text!("Candidate: ", commit.clone(), " patch ", patch.clone()),
        text!(
            "Baseline: ",
            base_commit.clone(),
            " patch ",
            base_patch.clone()
        ),
        Text::new(),
        Text::from("| member | low | high | tolerance | verdict |"),
        Text::from("| --- | --- | --- | --- | --- |"),
    ];
    lines.extend(rows);
    let reasons = listed(index(result, "ticket", "reasons")?, "reasons", "reason")?;
    let none = [Text::from("none")];
    let reasons = if reasons.is_empty() {
        none.iter().collect()
    } else {
        reasons
    };
    for (heading, items) in [
        ("Reasons:", reasons),
        (
            "Requalification:",
            listed(
                index(result, "ticket", "requalification")?,
                "requalification",
                "requalification item",
            )?,
        ),
        (
            "Frozen Step 8 rules kept:",
            listed(
                index(result, "ticket", "frozen")?,
                "frozen rules",
                "frozen item",
            )?,
        ),
    ] {
        lines.extend([Text::new(), Text::from(heading)]);
        lines.extend(items.into_iter().map(|item| text!("- ", item.clone())));
    }
    lines.extend([
        Text::new(),
        text!("Retained receipt SHA-256: ", receipt_sha256.clone()),
        text!("Gate head: ", head.clone()),
        Text::new(),
    ]);
    if lines
        .iter()
        .any(|line| !line.is_empty() && !line.is_printable())
    {
        return refused(UNPRINTABLE);
    }
    Ok(Text::join("\n", &lines))
}

fn revision(value: Option<&Value>) -> Option<[&Text; 2]> {
    let value = value.filter(|value| is_revision(value))?;
    match (
        index(value, "revision", "commit"),
        index(value, "revision", "patch_sha256"),
    ) {
        (Ok(Value::String(commit)), Ok(Value::String(patch))) => Some([commit, patch]),
        _ => None,
    }
}

fn row(key: &Text, entry: &Value, member: &Value) -> Result<Text, Refusal> {
    let low = double(side(entry, key, 0)?, key)?;
    let high = double(side(entry, key, 1)?, key)?;
    let tolerance = double(index(entry, "bound entry", "tolerance")?, key)?;
    let verdict = printed(member, "member verdict")?;
    Ok(text!(
        "| ",
        key.clone(),
        " | ",
        bound_text(low, "unbounded"),
        " | ",
        bound_text(high, "unbounded"),
        " | ",
        bound_text(tolerance, "unscored"),
        " | ",
        verdict.clone(),
        " |"
    ))
}

fn side<'a>(entry: &'a Value, key: &Text, at: usize) -> Result<&'a Value, Refusal> {
    match index(entry, "bound entry", "bound")? {
        Value::Array(sides) => sides
            .get(at)
            .ok_or_else(|| fault(text!("the bound of ", key.repr(), " holds no side ", at))),
        other => Err(fault(text!(
            "the bound ",
            repr(other),
            " of ",
            key.repr(),
            " is no list"
        ))),
    }
}

fn double(value: &Value, key: &Text) -> Result<Option<f64>, Refusal> {
    match value {
        Value::Null => Ok(None),
        Value::Float(value) => Ok(Some(*value)),
        other => Err(fault(text!(
            "the bound value ",
            repr(other),
            " of ",
            key.repr(),
            " is no double"
        ))),
    }
}

fn printed<'a>(value: &'a Value, of: &str) -> Result<&'a Text, Refusal> {
    match value {
        Value::String(text) => Ok(text),
        other => Err(fault(text!("the ", of, " ", repr(other), " is no text"))),
    }
}

fn listed<'a>(value: &'a Value, of: &str, item: &str) -> Result<Vec<&'a Text>, Refusal> {
    let Value::Array(items) = value else {
        return Err(fault(text!("the ", of, " ", repr(value), " is no list")));
    };
    items.iter().map(|value| printed(value, item)).collect()
}

#[cfg(test)]
#[path = "ticket_tests.rs"]
mod tests;
