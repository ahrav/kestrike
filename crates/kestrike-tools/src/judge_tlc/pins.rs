//! The TLC judge's `pins` command prints a registry entry for each case the judgment of a run credits.

use std::path::Path;

use super::derive::judgment;
use super::registry::{entry, read_evidence, runner};
use crate::genmc::refusal::{Error, tool_failure};
use crate::json::{self, Value};
use crate::python;
use crate::text::{self, Text};
use crate::tla_check::{self, PROFILES};

fn profile_of(argv: &[Text]) -> Option<&Text> {
    let tier = Text::from("--tier");
    let before_last = &argv[..argv.len().saturating_sub(1)];
    before_last
        .iter()
        .position(|word| *word == tier)
        .map(|at| &argv[at + 1])
}

/// `pins` returns one line for each case of `tla_check::cases()` that the judgment of the profile
/// `tlc.argv` names credits, in name order, the lines joined by `,` and a line feed. A completing
/// case's entry holds the `distinct` count the judgment read from its `tlc.log`.
///
/// # Errors
///
/// `pins` returns the judgment's error, a tool failure for a `tlc.argv` that names no profile, and the
/// tool failure `tlc.argv changed while it was judged` where the judged `tlc.argv` differs from the
/// bytes that named the profile.
pub fn pins(top: &Path, evidence: &Path) -> Result<String, Error> {
    let bytes = read_evidence(evidence, Path::new("tlc.argv"))
        .map_err(|words| tool_failure(format!("the lane recorded no runner command: {words}")))?;
    let digest = python::hexdigest(&bytes);
    let decoded = String::from_utf8(bytes).map_err(|error| {
        tool_failure(format!(
            "the lane recorded no runner command: the bytes are not UTF-8 from byte {}",
            error.utf8_error().valid_up_to()
        ))
    })?;
    let argv = Text::from(text::newlines(decoded)).splitlines();
    let profile = profile_of(&argv)
        .and_then(Text::to_str)
        .filter(|profile| PROFILES.iter().any(|(name, _)| name == profile))
        .ok_or_else(|| {
            let listed = Value::Array(argv.iter().cloned().map(Value::String).collect());
            tool_failure(format!(
                "the lane recorded no runner command with a profile: {}",
                python::repr(&listed)
            ))
        })?
        .to_owned();
    let credited = judgment(top, evidence, &profile, false, true).verdict?;
    if credited.judged.digests.get("tlc.argv") != Some(&digest) {
        return Err(tool_failure(
            "tlc.argv changed while it was judged".to_owned(),
        ));
    }
    let bounds = &credited.judged.bounds;
    let mut cases: Vec<_> = tla_check::cases()
        .into_iter()
        .filter(|case| bounds.get(&case.name).is_some())
        .collect();
    cases.sort_by(|left, right| left.name.cmp(&right.name));
    let source = top.join("tla");
    let mut lines = Vec::new();
    for case in &cases {
        let distinct = match bounds.get(&case.name) {
            Some(Value::Object(held)) if tla_check::completes(case).map_err(runner)? => {
                match held.get("distinct") {
                    Some(Value::Integer(count)) => Some(count.clone()),
                    _ => None,
                }
            }
            _ => None,
        };
        let found = entry(case, &source, distinct)?;
        let name = json::line(&Value::String(Text::from(case.name.as_str())));
        lines.push(format!("    {name}: {}", json::line(&Value::Object(found))));
    }
    Ok(lines.join(",\n"))
}
