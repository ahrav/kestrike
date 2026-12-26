//! The binder's witnesses among a console's reports: [`ordered`] checks the first positions of
//! [`REPORTS`], and [`namespace_gaps`] compares the reports that start with `namespace ` with the
//! expected witnesses as a multiset and then their place behind the first `released`.

use crate::json::Value;
use crate::python;
use crate::text::Text;

/// In a passing run, the first occurrences of the binder's witnesses follow this order.
pub const REPORTS: [&str; 7] = [
    "default refused",
    "substituted file refused",
    "other block node refused",
    "holder refused",
    "claimed",
    "bound",
    "released",
];

const TOOLS: &str = "namespace tools ready";

/// On a mismatch, [`namespace_gaps`] lists up to [`LISTED`] actual reports and counts the rest.
pub(super) const LISTED: usize = 32;

/// A witness matches a whole report alone, and only its first position counts, so a later repeat
/// changes no verdict.
pub fn ordered<S: AsRef<str>>(reports: &[S]) -> bool {
    let found: Vec<usize> = REPORTS
        .iter()
        .filter_map(|witness| first(reports, witness))
        .collect();
    found.len() == REPORTS.len() && found.is_sorted()
}

fn first<S: AsRef<str>>(reports: &[S], wanted: &str) -> Option<usize> {
    reports.iter().position(|report| report.as_ref() == wanted)
}

pub fn namespace_gaps<S: AsRef<str>>(reports: &[S], ids: &[Text]) -> Vec<String> {
    let members: Vec<Text> = reports
        .iter()
        .map(AsRef::as_ref)
        .filter(|report| report.starts_with("namespace "))
        .map(Text::from)
        .collect();
    let expected: Vec<Text> = std::iter::once(Text::from(TOOLS))
        .chain(ids.iter().map(witness))
        .collect();
    if sorted(&members) != sorted(&expected) {
        let shown = &members[..members.len().min(LISTED)];
        let rest = match members.len().saturating_sub(LISTED) {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        return vec![format!(
            "namespace witnesses differ: expected {}, got {}{rest}",
            listed(&expected),
            listed(shown)
        )];
    }
    let earliest = expected
        .iter()
        .filter_map(|wanted| reports.iter().position(|report| *wanted == report.as_ref()))
        .min();
    match (first(reports, "released"), earliest) {
        (Some(released), Some(earliest)) if released <= earliest => Vec::new(),
        _ => vec!["namespace witnesses must follow binder release".to_owned()],
    }
}

pub(super) fn witness(id: &Text) -> Text {
    let mut report = Text::from("namespace ");
    report.push_text(id);
    report.push_str(" passed");
    report
}

fn sorted(texts: &[Text]) -> Vec<&Text> {
    let mut sorted: Vec<&Text> = texts.iter().collect();
    sorted.sort();
    sorted
}

fn listed(texts: &[Text]) -> String {
    python::repr(&Value::Array(
        texts.iter().cloned().map(Value::String).collect(),
    ))
}
