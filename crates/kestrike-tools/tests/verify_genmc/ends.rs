use std::path::Path;

use super::{Host, Verdict, verified_in};
use crate::genmc_declaration::{Scratch, object, string};

fn crash(verdict: &Verdict) -> Option<&str> {
    object(&verdict.report).get("crash").map(string)
}

/// `credited` starts the verifier's read-only `credit` of the GenMC lane `module` over `evidence`
/// in `cwd`. Each value is attached to its option with `=`, so a value that begins with a dash
/// reaches the verifier's parser as a value.
fn credited(host: &Host, cwd: &Path, module: &str, evidence: &str) -> Verdict {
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
    verified_in(cwd, &args, &host.env())
}

/// From the evidence directory's parent, the verifier credits `-lane` for profile `pr`, and
/// `judge-genmc derive` receives module `-x` as a profile and refuses credit with `uncovered-lane`.
#[test]
fn values_that_begin_with_a_dash_reach_judge_genmc_as_values() {
    let scratch = Scratch::new("verify-dash");
    let host = Host::new(scratch.path().join("host"));
    let judged = host.judged("pr", &[]);
    std::fs::rename(&judged, host.dir.join("-lane")).expect("the evidence is renamed");
    let verdict = credited(&host, &host.dir, "pr", "-lane");
    assert_eq!(
        (verdict.code, crash(&verdict)),
        (0, None),
        "{}",
        verdict.text
    );
    let verdict = credited(&host, &host.dir, "-x", "-lane");
    assert_eq!(crash(&verdict), None, "{}", verdict.text);
    assert!(
        verdict.codes().contains(&"uncovered-lane"),
        "{}",
        verdict.text
    );
}
