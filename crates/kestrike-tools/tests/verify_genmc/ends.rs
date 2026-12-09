use std::path::{Path, PathBuf};

use super::{BINARY, Host, Verdict, profile, shown, verified_in};
use crate::genmc_declaration::{ROOT, Scratch, object, string};

fn standin(command: &str, end: &str) -> String {
    let top = shown(&ROOT);
    assert!(
        !BINARY.contains('\'') && !top.contains('\''),
        "the paths hold no apostrophe"
    );
    let run = format!("'{BINARY}' '{top}' \"$@\"");
    format!(
        "[ \"$8\" = {command} ] || exec {run}\n{}",
        end.replace("{run}", &run)
    )
}

fn crash(verdict: &Verdict) -> Option<&str> {
    object(&verdict.report).get("crash").map(string)
}

/// `credited` starts the verifier's read-only `credit` of the GenMC lane `module` over `evidence`
/// in `cwd`, with `genmc` as the words ahead of `bounded-start`. Each value is attached to its
/// option with `=`, so a value that begins with a dash reaches the verifier's parser as a value.
fn credited(host: &Host, cwd: &Path, module: &str, evidence: &str, genmc: &[&str]) -> Verdict {
    let args = [
        "credit".to_owned(),
        "--job=genmc".to_owned(),
        format!("--module={module}"),
        format!("--receipt={evidence}/receipt.json"),
        format!("--evidence={evidence}"),
        format!("--revision={}", super::REVISION),
        "--read-only".to_owned(),
    ];
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    verified_in(cwd, genmc, &args, &host.env())
}

fn planted(label: &str, rows: &[(&str, String, String)]) -> (Scratch, Host, PathBuf) {
    let scratch = Scratch::new(label);
    let host = Host::new(scratch.path().join("host"));
    let judged = host.judged("pr", &[]);
    let evidence = shown(&judged);
    let clean = standin("none", "");
    let control = credited(&host, &ROOT, "pr", evidence, &["sh", "-c", &clean, "sh"]);
    assert_eq!(
        (control.code, crash(&control)),
        (0, None),
        "{}",
        control.text
    );
    for (command, end, words) in rows {
        let script = standin(command, end);
        let verdict = credited(&host, &ROOT, "pr", evidence, &["sh", "-c", &script, "sh"]);
        let crashed =
            crash(&verdict).unwrap_or_else(|| panic!("{command} {end}: {}", verdict.text));
        assert!(
            crashed.contains(words.as_str()),
            "{command} {end}: {crashed}"
        );
        assert_eq!(verdict.code, 2, "{}", verdict.text);
    }
    (scratch, host, judged)
}

fn ended(words: &str) -> String {
    format!(" ended with {words}")
}

const LISTED: &str = "which is no list of declared cases";

#[test]
fn a_derive_pair_with_standard_error_no_utf_8_no_json_or_no_object_of_two_members_is_a_crash() {
    planted(
        "verify-ends-derive",
        &[
            (
                "derive",
                "{run}; echo w >&2".into(),
                ended("exit 0 and standard error 'w\\n'"),
            ),
            (
                "derive",
                "printf '\\377'".into(),
                " printed no UTF-8: ".into(),
            ),
            ("derive", "echo x".into(), " printed no JSON value: ".into()),
            (
                "derive",
                "echo '{}'".into(),
                "judge-genmc derive printed {}, which is no report and receipt".into(),
            ),
        ],
    );
}

#[test]
fn a_derive_pair_of_three_members_a_signal_a_refusal_or_no_start_is_a_crash() {
    let (scratch, host, judged) = planted(
        "verify-ends-signal",
        &[
            (
                "derive",
                "echo '{\"receipt\": {}, \"report\": {}, \"more\": 1}'".into(),
                "which is no report and receipt".into(),
            ),
            (
                "derive",
                "kill -TERM $$".into(),
                ended("exit -15 and standard error ''"),
            ),
            (
                "derive",
                "echo 'judge-genmc: a refusal' >&2; exit 2".into(),
                ended("exit 2 and standard error 'judge-genmc: a refusal\\n'"),
            ),
        ],
    );
    let absent = scratch.path().join("absent");
    let verdict = credited(&host, &ROOT, "pr", shown(&judged), &[shown(&absent)]);
    let crashed = crash(&verdict).unwrap_or_else(|| panic!("{}", verdict.text));
    assert!(crashed.contains(" cannot start: "), "{crashed}");
}

#[test]
fn a_cases_list_cut_repeated_undeclared_or_with_standard_error_is_a_crash() {
    let first = &profile("pr")[0];
    planted(
        "verify-ends-cases",
        &[
            (
                "cases",
                format!("printf '{first}'"),
                format!("printed '{first}', {LISTED}"),
            ),
            (
                "cases",
                format!("printf '{first}\\n{first}\\n'"),
                format!("printed '{first}\\n{first}\\n', {LISTED}"),
            ),
            (
                "cases",
                "printf 'no-such-case\\n'".into(),
                format!("printed 'no-such-case\\n', {LISTED}"),
            ),
            (
                "cases",
                "{run}; echo w >&2".into(),
                ended("exit 0 and standard error 'w\\n'"),
            ),
        ],
    );
}

#[test]
fn declared_sources_that_are_no_list_of_strings_are_a_crash() {
    planted(
        "verify-ends-sources",
        &[
            (
                "declared-sources",
                "echo '[1]'".into(),
                "judge-genmc declared-sources printed [1], which is no list of paths".into(),
            ),
            (
                "declared-sources",
                "echo '{}'".into(),
                "judge-genmc declared-sources printed {}, which is no list of paths".into(),
            ),
        ],
    );
}

/// From the evidence directory's parent, the verifier credits `-lane` for profile `pr`, and
/// `judge-genmc derive` receives module `-x` as a profile and refuses credit with `uncovered-lane`.
#[test]
fn values_that_begin_with_a_dash_reach_judge_genmc_as_values() {
    let scratch = Scratch::new("verify-dash");
    let host = Host::new(scratch.path().join("host"));
    let judged = host.judged("pr", &[]);
    std::fs::rename(&judged, host.dir.join("-lane")).expect("the evidence is renamed");
    let tool = [BINARY, shown(&ROOT)];
    let verdict = credited(&host, &host.dir, "pr", "-lane", &tool);
    assert_eq!(
        (verdict.code, crash(&verdict)),
        (0, None),
        "{}",
        verdict.text
    );
    let verdict = credited(&host, &host.dir, "-x", "-lane", &tool);
    assert_eq!(crash(&verdict), None, "{}", verdict.text);
    assert!(
        verdict.codes().contains(&"uncovered-lane"),
        "{}",
        verdict.text
    );
}
