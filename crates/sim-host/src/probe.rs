//! Each probe runs the build's own `campaign sim capabilities --profile`
//! against its archive, with the document's counts as `--set` values. A
//! verdict belongs to the probed [`Pair`] and to that child's exit.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use serde::Deserialize;

use crate::assignment::{Assignment, Document};
use crate::build;
use crate::capture::{self, Halt, Output};
use crate::file;

/// `judge` classifies exit 2 with nothing on standard output as `Unprobed`
/// when a line of standard error starts with `USAGE`, the opening words of
/// the launcher's usage text. A warning can stand ahead of it.
const USAGE: &str = "usage: campaign sim";

pub const UNPROBED: &str = "the build's launcher takes no --profile; its profiles went unprobed";

/// A build and what a probe asks it of a document: the sorted distinct
/// profiles and the counts.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pair {
    pub build: String,
    profiles: Vec<String>,
    counts: BTreeMap<String, u64>,
}

impl Pair {
    pub fn of(assignment: &Assignment) -> Self {
        Self::new(assignment.build(), &assignment.document)
    }

    pub fn new(build: &str, document: &Document) -> Self {
        let mut profiles = document.profiles.clone();
        profiles.sort();
        profiles.dedup();
        Self {
            build: build.to_owned(),
            profiles,
            counts: document.counts.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// Exit 0.
    Admitted,
    /// Exit 2 with the launcher's usage on standard error and nothing on
    /// standard output.
    Unprobed,
    /// Any other exit 2 that gives one reason.
    Refused(String),
}

#[derive(Deserialize)]
struct Line {
    reason: String,
}

/// The JSON `reason` of each line of standard output that holds one. The
/// launcher answers in one line, and it can print others beside it.
fn stated(output: &Output) -> Vec<String> {
    let lines = output.stdout.split(|byte| *byte == b'\n');
    lines
        .filter_map(|line| serde_json::from_slice::<Line>(line).ok())
        .map(|line| line.reason)
        .collect()
}

/// Exit 0 and exit 2 give a [`Verdict`]. Where standard output is blank,
/// [`Output::reason`] stands in for a stated reason.
///
/// # Errors
///
/// Every other exit code, with the reason, and an exit 2 whose standard
/// output holds text and no one reason.
fn judge(output: &Output) -> Result<Verdict, String> {
    let mut lines = output.stderr.split(|byte| *byte == b'\n');
    let mut stated = stated(output);
    stated.dedup();
    let silent = output.stdout.iter().all(u8::is_ascii_whitespace);
    match (output.code, stated.as_slice()) {
        (0, _) => Ok(Verdict::Admitted),
        (2, [reason]) => Ok(Verdict::Refused(reason.clone())),
        (2, _) if !silent => Err("campaign sim capabilities exited 2 with text on standard \
                                  output and no one refusal in it"
            .to_owned()),
        (2, _) if lines.any(|line| line.starts_with(USAGE.as_bytes())) => Ok(Verdict::Unprobed),
        (2, _) => Ok(Verdict::Refused(output.reason())),
        (code, stated) => Err(format!(
            "campaign sim capabilities exited {code}: {}",
            stated.first().cloned().unwrap_or_else(|| output.reason())
        )),
    }
}

/// `probe` uses the selected build's binary and archive after
/// `build::verify_recorded` succeeds. A launcher that predates `--set`
/// answers the counts with its usage, so it is asked again about the
/// profiles alone, and its counts are left to the sweep.
///
/// # Errors
///
/// `probe` propagates errors from build verification and [`ask`].
pub fn probe(state: &Path, pair: &Pair, halt: Halt) -> Result<Verdict, String> {
    build::verify_recorded(state, &pair.build)?;
    match ask(state, pair, &pair.counts, halt)? {
        Verdict::Unprobed if !pair.counts.is_empty() => ask(state, pair, &BTreeMap::new(), halt),
        verdict => Ok(verdict),
    }
}

/// `ask` creates a private `state/probe` directory for its run and attempts
/// to remove it after `capture::run` returns. The child's wait is
/// [`build::PROBE_WAIT`].
///
/// # Errors
///
/// `ask` propagates errors from removal of the previous `state/probe` entry,
/// creation of the private directory, the child's run and [`judge`].
fn ask(
    state: &Path,
    pair: &Pair,
    counts: &BTreeMap<String, u64>,
    halt: Halt,
) -> Result<Verdict, String> {
    let artifacts = state.join("probe");
    let shown = |error: std::io::Error| format!("{}: {error}", artifacts.display());
    file::remove_entry(&artifacts).map_err(shown)?;
    file::private_dir(&artifacts).map_err(shown)?;
    let mut command = Command::new(build::campaign(state, &pair.build));
    command
        .args(["sim", "capabilities", "--archive"])
        .arg(build::archive(state, &pair.build))
        .arg("--artifacts")
        .arg(&artifacts)
        .args(["--profile", &pair.profiles.join(",")]);
    for (key, count) in counts {
        command.args(["--set", &format!("{key}={count}")]);
    }
    let output = capture::run(
        "campaign sim capabilities",
        &mut command,
        build::PROBE_WAIT,
        16 << 20,
        halt,
    );
    let _ = file::remove_entry(&artifacts);
    judge(&output?)
}

#[cfg(test)]
mod tests {
    use super::{Pair, Verdict, judge};
    use crate::assignment::Document;
    use crate::capture::Output;

    const REFUSAL: &str = "profile x has no listed held bounds";

    fn output(code: i32, stdout: &str, stderr: &str) -> Output {
        Output {
            code,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }

    fn line() -> String {
        format!(
            "{{\"artifact\":\"/a\",\"capabilities\":null,\"class\":\"rejected\",\"reason\":\"{REFUSAL}\"}}\n"
        )
    }

    #[test]
    fn exit_0_admits_and_exit_2_refuses_with_the_launchers_reason() {
        assert_eq!(judge(&output(0, "{}\n", "")), Ok(Verdict::Admitted));
        assert_eq!(
            judge(&output(2, &line(), "")),
            Ok(Verdict::Refused(REFUSAL.to_owned()))
        );
        assert_eq!(
            judge(&output(2, "", "campaign sim: first\ncampaign sim: last\n")),
            Ok(Verdict::Refused("campaign sim: last".to_owned())),
            "standard error's last line stands in for a missing JSON line"
        );
    }

    #[test]
    fn exit_2_with_the_usage_on_standard_error_is_unprobed() {
        let usage =
            "usage: campaign sim archive --output DIR [--cargo PATH]\n       campaign sim run\n";
        assert_eq!(judge(&output(2, "", usage)), Ok(Verdict::Unprobed));
        assert_eq!(
            judge(&output(2, "", &format!("campaign sim: a warning\n{usage}"))),
            Ok(Verdict::Unprobed),
            "a warning stands ahead of the usage"
        );
        assert_eq!(
            judge(&output(
                2,
                "",
                "campaign sim: see the usage: campaign sim -h\n"
            )),
            Ok(Verdict::Refused(
                "campaign sim: see the usage: campaign sim -h".to_owned()
            )),
            "a refusal that names the usage inside a line"
        );
        assert_eq!(
            judge(&output(2, &line(), &format!("campaign sim: x\n{usage}"))),
            Ok(Verdict::Refused(REFUSAL.to_owned())),
            "a stated refusal stands beside the usage"
        );
        assert_eq!(
            judge(&output(0, "{}\n", usage)),
            Ok(Verdict::Admitted),
            "exit 0 admits whatever standard error holds"
        );
    }

    /// A launcher can print a line of its own ahead of its answer or behind it. Standard output that holds
    /// other text and no refusal, or two that differ, is no answer, also beside a usage text, which would
    /// have the counts go unjudged.
    #[test]
    fn a_refusal_stands_among_other_lines_and_output_that_holds_no_one_refusal_is_no_verdict() {
        let usage = "usage: campaign sim run\n";
        let other = line().replace(REFUSAL, "another reason");
        for stderr in ["", usage] {
            for stdout in [
                format!("a banner\n{}", line()),
                format!("{}a last line\n", line()),
            ] {
                assert_eq!(
                    judge(&output(2, &stdout, stderr)),
                    Ok(Verdict::Refused(REFUSAL.to_owned())),
                    "{stdout}{stderr}"
                );
            }
            for stdout in ["a banner\n".to_owned(), line() + &other] {
                let told = judge(&output(2, &stdout, stderr));
                assert!(told.is_err(), "{stdout}{stderr}: {told:?}");
            }
        }
    }

    #[test]
    fn every_other_exit_is_an_error_that_names_the_code_and_the_reason() {
        for code in [1, 3, 4, 5, 6, 64, 137] {
            assert_eq!(
                judge(&output(code, &line(), "")),
                Err(format!(
                    "campaign sim capabilities exited {code}: {REFUSAL}"
                ))
            );
        }
    }

    #[test]
    fn a_pair_holds_its_profiles_sorted_and_distinct_and_its_counts() {
        let document = |names: &[&str], turns: u64| {
            let text = serde_json::json!({
                "format": 1, "name": "sim", "profiles": names, "counts": {"turns": turns},
                "batch": 30, "wall": 600, "memory": 1, "processes": 1, "stint": 1,
            });
            Document::parse(text.to_string().as_bytes()).expect("a document")
        };
        let pair = Pair::new("b", &document(&["b", "a", "b"], 64));
        assert_eq!(pair.profiles, ["a", "b"]);
        assert_eq!(pair, Pair::new("b", &document(&["a", "b"], 64)));
        assert_ne!(pair, Pair::new("c", &document(&["a", "b"], 64)));
        assert_ne!(pair, Pair::new("b", &document(&["a"], 64)));
        assert_ne!(pair, Pair::new("b", &document(&["a", "b"], 65)));
    }
}
