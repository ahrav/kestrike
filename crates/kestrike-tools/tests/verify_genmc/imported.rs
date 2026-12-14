//! These cases check that `credit` accepts a GenMC receipt derived from the judge's evidence and
//! refuses it when the receipt, report or evidence file changes.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

use kestrike_tools::json::{self, Object, Value};

use super::{
    EXPECTED, Host, LIMIT, ROOT, Verdict, bounded, executable, genmc_records, patch_names,
    positive, put, read_json, sha256, shown, with,
};
use crate::fis_support::absent;
use crate::genmc_declaration::{Scratch, array, member, object, string, text};

fn pr_cases() -> Vec<&'static str> {
    array(member(member(&EXPECTED, "profiles"), "pr"))
        .iter()
        .map(string)
        .collect()
}

fn refuses_import(verdict: &Verdict) -> bool {
    verdict.refusals().iter().any(|refusal| {
        object(refusal).len() == 3
            && string(member(refusal, "code")) == "unbound-input"
            && member(refusal, "record") == &Value::Null
            && string(member(refusal, "reason"))
                == "the imported receipt differs from the receipt derived from the evidence"
    })
}

fn package_files() -> Vec<String> {
    let package = ROOT.join(string(member(&EXPECTED, "package")));
    let mut pending = vec![package.clone()];
    let mut files = Vec::new();
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("the package lists") {
            let path = entry.expect("the package lists").path();
            let below = path
                .strip_prefix(&package)
                .expect("a path below the package");
            if below.components().any(|part| part.as_os_str() == "target") {
                continue;
            }
            let kind = fs::symlink_metadata(&path)
                .expect("an entry's type")
                .file_type();
            if kind.is_dir() {
                pending.push(path);
            } else if path.is_file() {
                let relative = path
                    .strip_prefix(ROOT.as_path())
                    .expect("a path below the top");
                files.push(shown(relative).to_owned());
            }
        }
    }
    files.sort_unstable();
    files
}

/// `declared_inputs` lists the checkout inputs the imported case unbinds from a GenMC receipt: the
/// declaration, the recipe, the patches, the package's files, `sequence.rs`, five storage sources
/// and the transcribed files, each once at its first place.
fn declared_inputs() -> Vec<String> {
    let patched = patch_names()
        .into_iter()
        .map(|name| format!("verification/genmc/patches/{name}"));
    let storage = ["credit", "fill", "grace", "row", "word"]
        .map(|module| format!("crates/kestrike/src/storage/{module}.rs"));
    let transcribed = array(member(&EXPECTED, "transcribed"))
        .iter()
        .map(|name| string(name).to_owned());
    let mut declared: Vec<String> = Vec::new();
    for name in [
        "verification/genmc/expected.json",
        "verification/genmc/provision.sh",
    ]
    .map(str::to_owned)
    .into_iter()
    .chain(patched)
    .chain(package_files())
    .chain(["crates/kestrike/src/index/sequence.rs".to_owned()])
    .chain(storage)
    .chain(transcribed)
    {
        if !declared.contains(&name) {
            declared.push(name);
        }
    }
    declared
}

/// The derived receipt credits the `pr` records with three executions for each positive case and one
/// for each violation. `credit` rejects a relabelled receipt and a report whose profile differs from
/// the derived profile even when the receipt contains the updated digest. `credit` also rejects a
/// receipt with a missing or stale input digest, an identity record missing required members, and
/// forged credit for evidence that yields a refusal.
#[test]
fn an_imported_genmc_receipt_credits_only_when_its_evidence_derives_it() {
    let scratch = Scratch::new("verify-imported");
    let host = Host::new(scratch.path().join("host"));
    let evidence = host.judged("pr", &[]);
    let verdict = host.credit("pr", "receipt.json");
    assert_eq!(
        (verdict.code, verdict.refusals()),
        (0, &[][..]),
        "{}",
        verdict.text
    );
    let records = genmc_records();
    let pr: Vec<&str> = records
        .iter()
        .filter(|(_, module)| module == "pr")
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(verdict.obligations(), pr);
    let cases = member(&EXPECTED, "cases");
    let executions: u64 = pr_cases()
        .iter()
        .map(|name| {
            if string(member(member(cases, name), "expect")) == "positive" {
                3
            } else {
                1
            }
        })
        .sum();
    assert_eq!(
        json::text(member(&verdict.report, "executions")),
        executions.to_string()
    );

    let receipt = read_json(&evidence.join("receipt.json"));
    let relabelled = with(&receipt, "module", text("scheduled"));
    let relabelled = with(&relabelled, "lane", text("genmc scheduled"));
    let relabelled = with(
        &relabelled,
        "replay",
        text("bash scripts/rust-lane.sh genmc scheduled"),
    );
    put(&evidence.join("relabelled.json"), &json::line(&relabelled));
    let verdict = host.credit("scheduled", "relabelled.json");
    assert_eq!(verdict.code, 1, "{}", verdict.text);
    let differs = "the imported receipt differs from the receipt derived from the evidence";
    assert!(verdict.text.contains(differs), "{}", verdict.text);

    let report = read_json(&evidence.join("report.json"));
    put(
        &evidence.join("report.json"),
        &json::line(&with(&report, "profile", text("scheduled"))),
    );
    let inputs = with(
        member(&receipt, "inputs"),
        "report.json",
        text(&sha256(&evidence.join("report.json"))),
    );
    put(
        &evidence.join("swapped.json"),
        &json::line(&with(&receipt, "inputs", inputs)),
    );
    let verdict = host.credit("pr", "swapped.json");
    assert_eq!(verdict.code, 1, "{}", verdict.text);
    let derived = "report.json differs from the report derived from the evidence";
    assert!(verdict.text.contains(derived), "{}", verdict.text);
    let indented = json::indented(&report).expect("the report holds finite numbers");
    put(&evidence.join("report.json"), &format!("{indented}\n"));

    let declared = declared_inputs();
    assert!(
        declared
            .iter()
            .any(|name| name == "verification/genmc/packages/kernels/src/qualification.rs")
    );
    assert!(
        declared
            .iter()
            .any(|name| name == "crates/kestrike/src/index/sequence.rs")
    );
    let bound = object(member(&receipt, "inputs"));
    let missing: Vec<&String> = declared
        .iter()
        .filter(|name| bound.get(name).is_none())
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
    let mut unbound = Object::new();
    for (name, digest) in bound.iter().filter(|(name, _)| {
        !declared
            .iter()
            .any(|declared| name.to_str() == Some(declared.as_str()))
    }) {
        unbound.insert(name.clone(), digest.clone());
    }
    put(
        &evidence.join("receipt.json"),
        &json::line(&with(&receipt, "inputs", Value::Object(unbound))),
    );
    let verdict = host.credit("pr", "receipt.json");
    assert_eq!(verdict.code, 1, "{}", verdict.text);
    let reasons = verdict.reasons(Some("unbound-input"));
    let expected: Vec<String> = declared
        .iter()
        .map(|name| format!("the receipt binds no digest for {name}"))
        .collect();
    assert!(reasons.len() >= expected.len(), "{reasons:?}");
    assert_eq!(reasons[reasons.len() - expected.len()..], expected);
    for source in [
        "crates/kestrike/src/storage/grace.rs",
        "crates/kestrike/src/index/sequence.rs",
    ] {
        let stale = with(member(&receipt, "inputs"), source, text(&"0".repeat(64)));
        put(
            &evidence.join("receipt.json"),
            &json::line(&with(&receipt, "inputs", stale)),
        );
        let verdict = host.credit("pr", "receipt.json");
        assert_eq!(verdict.code, 1, "{}", verdict.text);
        let changed = format!("{source} changed since the receipt or is missing");
        assert!(
            verdict.reasons(None).contains(&changed.as_str()),
            "{}",
            verdict.text
        );
    }
    put(&evidence.join("receipt.json"), &json::line(&receipt));
    put(&evidence.join("identity.json"), "{\"binary\": {}}\n");
    let verdict = host.credit("pr", "receipt.json");
    assert_eq!(verdict.code, 1, "{}", verdict.text);
    assert!(
        verdict.codes().contains(&"unbound-input"),
        "{}",
        verdict.text
    );
    let mut compiler = object(member(&read_json(&host.dir.join("identity.json")), "rustc")).clone();
    compiler
        .remove("sha256")
        .expect("the identity's rustc digest");
    let identity = with(
        &read_json(&host.dir.join("identity.json")),
        "rustc",
        Value::Object(compiler),
    );
    put(&evidence.join("identity.json"), &json::line(&identity));
    let inputs = with(
        member(&receipt, "inputs"),
        "identity.json",
        text(&sha256(&evidence.join("identity.json"))),
    );
    put(
        &evidence.join("receipt.json"),
        &json::line(&with(&receipt, "inputs", inputs)),
    );
    let verdict = host.credit("pr", "receipt.json");
    assert_eq!(verdict.code, 1, "{}", verdict.text);
    assert!(
        verdict.codes().contains(&"unbound-input"),
        "{}",
        verdict.text
    );
    let all = verdict.reasons(None);
    assert!(
        !all.iter()
            .any(|reason| reason.contains("changed since the receipt")),
        "{all:?}"
    );

    let evidence = host.judged("pr", &[("sb_relaxed", positive(3))]);
    assert_eq!(
        member(&read_json(&evidence.join("report.json")), "credited"),
        &Value::Bool(false)
    );
    let mut forged = object(&read_json(&evidence.join("receipt.json"))).clone();
    let mut selection = Object::new();
    selection.insert("credited", Value::Bool(true));
    selection.insert("reason", Value::Null);
    forged.insert("detail", Value::Null);
    forged.insert("selection", Value::Object(selection));
    forged.insert("executions", Value::Integer(1_u64.into()));
    forged.insert(
        "executed",
        Value::Array(pr_cases().into_iter().map(text).collect()),
    );
    put(
        &evidence.join("receipt.json"),
        &json::line(&Value::Object(forged)),
    );
    let verdict = host.credit("pr", "receipt.json");
    assert_eq!(verdict.code, 1, "{}", verdict.text);
    assert!(refuses_import(&verdict), "{}", verdict.text);
}

fn marking(marker: &Path) -> String {
    let quoted = shown(marker).replace('\'', "'\\''");
    format!("#!/bin/sh\n: > '{quoted}'\n")
}

/// The control arm starts both stand-ins as the lane starts them and sees both markers, so a broken
/// stand-in cannot hide a start during the import.
#[test]
fn an_imported_checker_receipt_runs_and_reads_no_tool_its_identity_names() {
    let scratch = Scratch::new("verify-tools");
    let host = Host::new(scratch.path().join("host"));
    let evidence = host.judged("pr", &[]);
    let (ldd_ran, rustc_ran) = (host.dir.join("ran-ldd"), host.dir.join("ran-rustc"));
    executable(&host.ldd(), &marking(&ldd_ran));
    let identity = read_json(&evidence.join("identity.json"));
    let toolchain = string(member(member(&identity, "rustc"), "toolchain"));
    assert_eq!(toolchain, shown(&host.sysroot()));
    let rustc = host.sysroot().join("bin/rustc");
    executable(&rustc, &marking(&rustc_ran));
    for directory in ["genmc-lib", "genmc-std"] {
        fs::remove_dir_all(host.dir.join(directory)).expect("the fixture's directory is removed");
    }
    let verdict = host.credit_in(&evidence, "pr", "receipt.json", true);
    assert_eq!(
        (verdict.code, verdict.refusals()),
        (0, &[][..]),
        "{}",
        verdict.text
    );
    assert!(
        absent(&ldd_ran) && absent(&rustc_ran),
        "the import ran a program its receipt's identity names"
    );

    let mut ldd = Command::new("/bin/sh");
    ldd.args(["-c", "ldd \"$1\"", "sh"])
        .arg(host.dir.join("genmc-bin/genmc"))
        .envs(host.env());
    assert!(bounded(ldd, LIMIT).status.success());
    let mut compiler = Command::new(&rustc);
    compiler.arg("-vV").envs(host.env());
    assert!(bounded(compiler, LIMIT).status.success());
    assert!(
        !absent(&ldd_ran) && !absent(&rustc_ran),
        "a stand-in wrote no marker when started"
    );
}

/// A scheduled run judges the `pr` cases with its own, so its receipt credits the records of both
/// modules.
#[test]
fn a_scheduled_genmc_receipt_credits_every_record_its_run_judges() {
    let scratch = Scratch::new("verify-scheduled");
    let host = Host::new(scratch.path().join("host"));
    host.judged("scheduled", &[]);
    let verdict = host.credit("scheduled", "receipt.json");
    assert_eq!(
        (verdict.code, verdict.refusals()),
        (0, &[][..]),
        "{}",
        verdict.text
    );
    let records = genmc_records();
    let modules: BTreeSet<&str> = records.iter().map(|(_, module)| module.as_str()).collect();
    assert_eq!(modules, BTreeSet::from(["pr", "scheduled"]));
    let ids: Vec<&str> = records.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(verdict.obligations(), ids);
}
