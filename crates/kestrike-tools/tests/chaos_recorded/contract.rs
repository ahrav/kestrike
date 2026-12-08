//! For each recorded row of the validator, the replay runs `chaos_contract::entry::run` on the row's
//! tree with the row's arguments and compares standard output, standard error, the exit code and
//! the tree, which the validator leaves as it was.
//!
//! The replay starts the entry under the script's file name, so the usage text the entry composes
//! from that name is compared byte for byte. The row's environment is the recorder's: the search
//! path and the locale `git` starts under, and the variables the row adds.
//!
//! Each row holds a rule of a frozen script. A change that departs from such a rule by intent
//! retires the affected rows and records the reason for each retirement.

use std::ffi::OsString;

use kestrike_tools::chaos_contract::entry::run;
use kestrike_tools::environ::Environ;
use kestrike_tools::json::Object;

use super::support::{
    Outcome, Part, Tree, document, found, items_of, marked, object, replayed, rules, string,
    text_of, with_exit, with_text,
};

/// The entry uses `PROGRAM` in its usage text, so the replay supplies the recorded script name.
const PROGRAM: &str = "validate_contract.py";

/// The variables the recorder started the script with.
const ENVIRONMENT: [(&str, &str); 2] = [("LC_ALL", "C.UTF-8"), ("PATH", "/usr/bin:/bin")];

fn validated(tree: &Tree, row: &Object) -> Outcome {
    let words = items_of(row, "args").iter();
    let args: Vec<OsString> = words
        .map(|word| OsString::from(tree.fill(string(word).expect("an argument is text"))))
        .collect();
    let mut environ: Environ = ENVIRONMENT
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
    for (name, value) in row
        .get("env")
        .and_then(object)
        .into_iter()
        .flat_map(Object::iter)
    {
        let value = tree.fill(string(value).expect("a variable's value is text"));
        environ.push((
            name.to_os().expect("a variable's name"),
            OsString::from(value),
        ));
    }
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = run(PROGRAM, &args, &environ, &mut stdout, &mut stderr);
    Outcome {
        stdout,
        stderr,
        exit,
    }
}

fn adapted(row: &Object, _: Part<'_>, recorded: String, gave: &[u8]) -> Result<String, String> {
    Ok(marked(&rules(row, &[]), recorded, gave))
}

/// `CODES` lists the script's finding codes. For each code, `every_finding_code_stands_in_a_row`
/// requires at least one recorded row containing that code in `stdout` or `stderr`.
const CODES: [&str; 96] = [
    "bad-agreed",
    "bad-control-scenario",
    "bad-excluded",
    "bad-id",
    "bad-judge-path",
    "bad-kind",
    "bad-parameter",
    "bad-runs-required",
    "bad-schema",
    "bad-status",
    "broken-run-not-recorded",
    "broken-without-receipt",
    "build-unchecked",
    "build-without-runs",
    "control-missing",
    "control-not-rejected",
    "control-run-invalid",
    "control-without-row",
    "duplicate-evidence",
    "duplicate-id",
    "fixed-without-broken",
    "freeze-unchecked",
    "frozen-exclusion-removed",
    "frozen-ledger-changed",
    "frozen-path-changed",
    "frozen-path-empty",
    "frozen-path-outside-root",
    "frozen-row-changed",
    "frozen-row-removed",
    "harness-not-frozen",
    "held-after-broken-build",
    "held-with-broken-run",
    "incomplete-receipts",
    "inconsistent-receipts",
    "judge-names-another-row",
    "judge-not-frozen",
    "latest-build-ambiguous",
    "malformed-run",
    "missing-control",
    "missing-deadline",
    "missing-fault",
    "missing-fence",
    "missing-fence-probe",
    "missing-injection-oracle",
    "missing-invariants",
    "missing-judge",
    "missing-judge-script",
    "missing-load",
    "missing-load-delivery",
    "missing-oracle",
    "missing-property",
    "missing-reach",
    "missing-restoration",
    "missing-source",
    "missing-stop-conditions",
    "missing-text",
    "missing-threshold",
    "missing-witness",
    "no-budgets",
    "no-differences",
    "no-fences",
    "no-frozen-paths",
    "no-invariants",
    "no-scenarios",
    "no-scope",
    "no-telemetry",
    "no-tools",
    "no-trusted-base",
    "outside-envelope",
    "policy-not-frozen",
    "probe-missing",
    "probe-not-refused",
    "probe-without-identity",
    "project-not-frozen",
    "receipts-differ",
    "receipts-without-run",
    "root-unchecked",
    "row-changed-after-run",
    "run-without-receipts",
    "stale-claim",
    "stale-control",
    "stale-probe",
    "stale-receipt",
    "status-unchecked",
    "status-without-receipts",
    "too-few-held-runs",
    "too-few-held-runs-for-fix",
    "unexpected-receipt-file",
    "unfrozen-row",
    "unknown-field",
    "unknown-invariant",
    "unknown-parent",
    "unused-invariant",
    "witness-missing",
    "witness-not-in-receipt",
    "wrapped-list-item",
];

#[test]
fn every_finding_code_stands_in_a_row() {
    let (document, _) = document("contract_recorded.json");
    let mut held = std::collections::BTreeSet::new();
    for row in document.rows() {
        for key in ["stdout", "stderr"] {
            for line in text_of(row, key).lines() {
                let mut parts = line.split(": ");
                if let (Some(_), Some(code)) = (parts.next(), parts.next()) {
                    held.insert(code);
                }
            }
        }
    }
    let absent: Vec<&str> = CODES
        .into_iter()
        .filter(|code| !held.contains(code))
        .collect();
    assert_eq!(absent, [""; 0]);
    let passing = document
        .rows()
        .filter(|row| text_of(row, "stdout").is_empty() && text_of(row, "stderr").is_empty());
    assert!(
        passing.count() >= 5,
        "the file holds rows the validator passes with no line"
    );
}

#[test]
fn the_validator_gives_each_recorded_row() {
    let (document, rows) = document("contract_recorded.json");
    assert_eq!(replayed(&document, &[], &validated, &adapted), rows);
}

#[test]
fn an_altered_finding_and_a_removed_refusal_make_the_replay_fail() {
    let (document, _) = document("contract_recorded.json");
    let row = |id: &str| {
        let row = document.rows().find(|row| text_of(row, "id") == id);
        row.unwrap_or_else(|| panic!("the validator's file holds the row {id}"))
    };
    let finding = row("bad-kind");
    assert_eq!(found(&document, finding, &validated, &adapted), [""; 0]);
    let line = text_of(finding, "stdout").replace(": bad-kind: ", ": bad-agreed: ");
    let differences = found(
        &document,
        &with_text(finding, "stdout", &line),
        &validated,
        &adapted,
    );
    assert!(
        differences.iter().any(|one| one.starts_with("stdout: ")),
        "{differences:?}"
    );
    let clean = with_exit(&with_text(finding, "stdout", ""), 0);
    let differences = found(&document, &clean, &validated, &adapted);
    assert!(
        differences.iter().any(|one| one.starts_with("exit: ")),
        "{differences:?}"
    );
    for id in ["claim-needs-a-project", "ledger-absent"] {
        let refused = row(id);
        assert_eq!(
            found(&document, refused, &validated, &adapted),
            [""; 0],
            "{id}"
        );
        let silent = with_exit(&with_text(refused, "stderr", ""), 0);
        let differences = found(&document, &silent, &validated, &adapted);
        assert!(
            differences.iter().any(|one| one.starts_with("stderr: ")),
            "{id}: {differences:?}"
        );
        assert!(
            differences.iter().any(|one| one.starts_with("exit: ")),
            "{id}: {differences:?}"
        );
    }
    let passing = row("held-at-the-freeze");
    assert_eq!(found(&document, passing, &validated, &adapted), [""; 0]);
    let refused = with_exit(&with_text(passing, "stdout", "ledger: bad-schema: x\n"), 1);
    assert_eq!(found(&document, &refused, &validated, &adapted).len(), 2);
}
