//! The rows that the measure hands over: their ids, and the split of a targets file by them.
//!
//! The judge names its own measures alone, so each row has the name of the judge's measure that it is and [`SUFFIX`] behind
//! it, and a span relays the judge's line under the row's own id. The judge run of a span is handed no targets file. The
//! split serves the entry of a candidate's run, which looks for each of the measure's ids in the file ahead of the bind.
//!
//! Invariants:
//!
//! - OWN-ROWS: a copy holds the asked rows of this module and no other row of the file: no sealed row, whose id has no
//!   such suffix, and no row that another case measures. A row's figures stand in its copy as the file spells them.

use serde_json::Value;

use super::super::cell::json;
use super::super::io2::relay::Copied;

/// What stands behind the judge's name of a measure in the id of a row of this module.
pub(super) const SUFFIX: &str = "-duties-capture";
/// The judge's name of the row that the hit span hands over: the 99th percentile of a hit, in milliseconds.
pub(super) const HIT: &str = "hit-latency-p99";
/// The judge's name of the row that the fill span hands over: the 99th percentile of an acknowledged fill, in milliseconds.
pub(super) const FILL: &str = "fill-latency-p99";
/// The rows of the measure, by the judge's names. Each span asks its own of them.
pub(super) const ROWS: [&str; 2] = [HIT, FILL];

/// The id of `row`, one of [`ROWS`], in a targets file of `kind`.
pub(super) fn id(kind: &str, row: &str) -> String {
    format!("{kind}.{row}{SUFFIX}")
}

/// The copy of the targets file `targets` that holds `rows`, of [`ROWS`]: the file's rows of those ids in its order, each
/// under the judge's name, and no other row. A file that holds none of them gives a copy of no row.
///
/// # Errors
///
/// The refusal of the io2 module's split, which holds each row of the file to the judge's own rules: a file that does not
/// read, a row of no id of its kind, a retired member, or an id that stands twice.
pub(super) fn copy_of(targets: &[u8], rows: &[&str]) -> Result<Vec<u8>, String> {
    use json::Value as Read;
    super::super::io2::relay::copy_of(targets, Copied::None)?;
    let Read::Object(mut root) = json::parse(targets)? else {
        return Err("the targets file: no object".to_owned());
    };
    let kind = root.iter().find_map(|(name, value)| match value {
        Read::Text(kind) if name == "kind" => Some(kind.clone()),
        _ => None,
    });
    let kind = kind.ok_or("the targets file: no kind")?;
    let asked = |id: &str| rows.iter().find(|row| self::id(&kind, row) == id);
    for (name, value) in &mut root {
        let Read::Array(held) = value else { continue };
        if name != "targets" {
            continue;
        }
        held.retain_mut(|row| {
            let Read::Object(members) = row else {
                return false;
            };
            let id = members.iter_mut().find_map(|(name, value)| match value {
                Read::Text(id) if name == "id" => Some(id),
                _ => None,
            });
            let own = id.and_then(|id| Some((asked(id)?, id)));
            own.map(|(row, id)| *id = format!("{kind}.{row}")).is_some()
        });
    }
    let mut text = String::new();
    written(&Read::Object(root), &mut text);
    Ok(text.into_bytes())
}

/// Writes `value`, a tree of the cell's reader, behind `text` as JSON with no space between its tokens. An integer and a
/// decimal stand as the file spelled them, so no figure passes through a binary float.
fn written(value: &json::Value, text: &mut String) {
    use json::Value as Read;
    let quoted = |text: &str| Value::from(text).to_string();
    match value {
        Read::Null => text.push_str("null"),
        Read::Bool(set) => text.push_str(&set.to_string()),
        Read::Integer(integer) => text.push_str(&integer.to_string()),
        Read::Decimal(token) => text.push_str(token),
        Read::Text(characters) => text.push_str(&quoted(characters)),
        Read::Array(items) => {
            for (at, item) in items.iter().enumerate() {
                text.push(if at == 0 { '[' } else { ',' });
                written(item, text);
            }
            text.push_str(if items.is_empty() { "[]" } else { "]" });
        }
        Read::Object(members) => {
            for (at, (key, member)) in members.iter().enumerate() {
                text.push(if at == 0 { '{' } else { ',' });
                text.push_str(&quoted(key));
                text.push(':');
                written(member, text);
            }
            text.push_str(if members.is_empty() { "{}" } else { "}" });
        }
    }
}
