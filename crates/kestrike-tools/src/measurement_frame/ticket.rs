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
/// whose `Gate head:` line holds `head`; the text ends with a line feed.
pub fn ticket(receipt: &Value, receipt_sha256: &Text, head: &Text) -> Result<Text, Refusal> {
    let section = match receipt {
        Value::Object(members) => members.get("comparison"),
        _ => None,
    };
    let result = match section {
        Some(Value::Object(members)) => members.get("ticket"),
        _ => None,
    };
    let (Some(section), Some(result @ Value::Object(members))) = (section, result) else {
        return Err(Refusal::refused(Text::from(NO_VERDICT)));
    };
    let verdict = match members.get("verdict") {
        Some(Value::String(verdict)) if VERDICTS.iter().any(|name| verdict == name) => verdict,
        _ => return Err(Refusal::refused(Text::from(NO_VERDICT))),
    };
    if !COMMIT.fullmatch(head) {
        return Err(Refusal::refused(text!(
            "gate head ",
            head.repr(),
            " is no 40-hex commit"
        )));
    }
    let comparison = object(section, "comparison")?;
    let candidate = comparison.get("revision").unwrap_or(&Value::Null);
    let baseline = comparison.get("baseline").unwrap_or(&Value::Null);
    if !(is_revision(candidate) && is_revision(baseline)) {
        return Err(Refusal::refused(Text::from(NO_REVISION)));
    }
    let [commit, patch] = pair(candidate)?;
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
            None | Some(Value::Null) => text!(
                "| ",
                key.clone(),
                if *key == H {
                    " | hit gate"
                } else {
                    " | no judge"
                },
                " | | | ",
                printed(member, "member verdict")?.clone(),
                " |"
            ),
            Some(entry) => row(key, entry, printed(member, "member verdict")?)?,
        });
    }
    let cites = match target {
        Value::Object(_) => text!(
            "Target: cell ",
            printed(index(target, "target", "cell")?, "target's cell")?.clone(),
            " of campaign artifact ",
            printed(
                index(target, "target", "campaign_sha256")?,
                "target's campaign_sha256"
            )?
            .clone(),
            " (receipt ",
            printed(
                index(target, "target", "receipt_sha256")?,
                "target's receipt_sha256"
            )?
            .clone(),
            ")"
        ),
        _ => Text::from("Target: no resolved campaign artifact and cell"),
    };
    let [base_commit, base_patch] = pair(baseline)?;
    let mut lines = vec![
        cites,
        text!("Bound verdict: ", verdict.clone()),
        Text::from(if *verdict == PASS {
            "Merges as a performance change: yes"
        } else {
            "Merges as a performance change: no"
        }),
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
    lines.extend([Text::new(), Text::from("Reasons:")]);
    let reasons = listed(index(result, "ticket", "reasons")?, "ticket's reasons")?;
    if reasons.is_empty() {
        lines.push(Text::from("- none"));
    }
    lines.extend(
        reasons
            .into_iter()
            .map(|reason| text!("- ", reason.clone())),
    );
    for (key, heading) in [
        ("requalification", "Requalification:"),
        ("frozen", "Frozen Step 8 rules kept:"),
    ] {
        let items = listed(index(result, "ticket", key)?, key)?;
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
        return Err(Refusal::refused(Text::from(UNPRINTABLE)));
    }
    Ok(Text::join("\n", &lines))
}

fn pair(revision: &Value) -> Result<[&Text; 2], Refusal> {
    Ok([
        printed(index(revision, "revision", "commit")?, "commit")?,
        printed(index(revision, "revision", "patch_sha256")?, "patch")?,
    ])
}

fn row(key: &Text, entry: &Value, verdict: &Text) -> Result<Text, Refusal> {
    let sides = match index(entry, "bound entry", "bound")? {
        Value::Array(sides) if sides.len() >= 2 => sides,
        other => {
            return Err(fault(text!(
                "the bound ",
                repr(other),
                " of ",
                key.clone(),
                " is no list of a low and a high side"
            )));
        }
    };
    let tolerance = index(entry, "bound entry", "tolerance")?;
    Ok(text!(
        "| ",
        key.clone(),
        " | ",
        bound_text(double(&sides[0], key)?, "unbounded"),
        " | ",
        bound_text(double(&sides[1], key)?, "unbounded"),
        " | ",
        bound_text(double(tolerance, key)?, "unscored"),
        " | ",
        verdict.clone(),
        " |"
    ))
}

fn double(value: &Value, key: &Text) -> Result<Option<f64>, Refusal> {
    match value {
        Value::Null => Ok(None),
        Value::Float(value) => Ok(Some(*value)),
        other => Err(fault(text!(
            "the bound value ",
            repr(other),
            " of ",
            key.clone(),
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

fn listed<'a>(value: &'a Value, of: &str) -> Result<Vec<&'a Text>, Refusal> {
    let Value::Array(items) = value else {
        return Err(fault(text!("the ", of, " ", repr(value), " is no list")));
    };
    items.iter().map(|item| printed(item, of)).collect()
}

#[cfg(test)]
#[path = "ticket_tests.rs"]
mod tests;
