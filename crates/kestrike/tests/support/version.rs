//! These helpers check a shipped binary's `--version` output.

use std::process::Output;

use kestrike::failover::rollout::{Family, FormatSet};

/// The revision that the build of this test was given, `None` for an absent value and for the empty one. Cargo
/// builds a test and the program it starts in one call, so under one value, and compiles each again where the
/// value that `option_env!` read has changed. The two differ where a later build under another value puts its
/// program at the same path and the test binary of the earlier one is then run by itself.
pub fn recorded() -> Option<String> {
    let value = option_env!("KESTRIKE_SOURCE_REVISION").unwrap_or_default();
    assert!(
        value.is_empty() || kestrike::version::is_revision(value),
        "the test's build names the revision {value:?}"
    );
    Some(value.to_owned()).filter(|value| !value.is_empty())
}

fn range((low, high): (u32, u32)) -> String {
    format!("{low}-{high}")
}

pub fn reads(family: Family) -> String {
    let declared = FormatSet::current().versions(family);
    format!("family={family:?} reads={}", range(declared.reads))
}

pub fn writes(family: Family) -> String {
    let declared = FormatSet::current().versions(family);
    format!("family={family:?} writes={}", range(declared.writes))
}

pub fn both(family: Family) -> String {
    let declared = FormatSet::current().versions(family);
    let (read, written) = (range(declared.reads), range(declared.writes));
    format!("family={family:?} reads={read} writes={written}")
}

#[track_caller]
pub fn assert_answer(name: &str, formats: &[String], output: &Output, what: &dyn std::fmt::Debug) {
    let revision = recorded();
    let mut text = format!("{name} {}\n", revision.as_deref().unwrap_or("unrecorded"));
    for line in formats {
        text.push_str(line);
        text.push('\n');
    }
    let (stdout, stderr) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert_eq!(stdout, text, "{what:?}: {stderr}");
    let (status, complaint) = match revision {
        Some(_) => (0, String::new()),
        None => (
            1,
            format!(
                "{name}: this build recorded no source revision: its build command gave no KESTRIKE_SOURCE_REVISION\n"
            ),
        ),
    };
    assert_eq!(output.status.code(), Some(status), "{what:?}: {stderr}");
    assert_eq!(stderr, complaint, "{what:?}");
}

pub fn read_range(line: &str) -> Option<(Family, (u32, u32))> {
    let (name, rest) = line.strip_prefix("family=")?.split_once(" reads=")?;
    let (low, high) = rest.split(' ').next()?.split_once('-')?;
    let family = (Family::ALL.into_iter()).find(|family| format!("{family:?}") == name)?;
    Some((family, (low.parse().ok()?, high.parse().ok()?)))
}
