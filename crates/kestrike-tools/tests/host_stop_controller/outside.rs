//! The judge reserves the evidence directory for its prescribed layout, so `run` requires the
//! operator file, the snapshot and any package other than the directory's `package.json` to
//! resolve outside it.

use std::fs;
use std::path::Path;

use super::plane::string;
use super::steps::Step;
use super::{COPY, Case, listing, set};
use crate::host_stop_support::linked;

const INSIDE: &str = " lies inside the evidence directory, where the judge admits no file outside \
                      its layout; keep it outside";
const THROUGH: &str = " is named by a path that leads through an entry of the evidence directory, \
                       where the judge admits no entry outside its layout; name it by a path \
                       that stays outside, and remove that entry where the judge's layout does \
                       not hold it";

pub(crate) fn refused_with_no_call(case: &mut Case, starts: &str, ends: &str) {
    case.write_operator();
    let before = listing(&case.evidence);
    let code = case.run();
    let output = case.output();
    assert_eq!(code, 2, "{output}");
    assert_eq!(case.ops(), Vec::<String>::new(), "{output}");
    assert_eq!(listing(&case.evidence), before, "{output}");
    assert_eq!(case.stdout(), "", "{output}");
    let stderr = case.stderr();
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    let line = format!("host-stop-controller: refused: {starts}");
    assert!(stderr.starts_with(&line), "{stderr}");
    assert!(
        stderr.ends_with(&format!("{ends}; nothing written\n")),
        "{stderr}"
    );
}

fn copy_snapshot(case: &Case, to: &Path) {
    fs::create_dir_all(to).expect("the snapshot's directory is made");
    for name in ["hosts.jsonl", "shards.jsonl"] {
        fs::copy(case.scratch.0.join("snapshot").join(name), to.join(name))
            .expect("the snapshot is copied");
    }
}

fn snapshot_at(case: &mut Case, path: &Path) {
    let path = path.to_str().expect("a case's path is UTF-8");
    set(&mut case.operator, &["snapshot"], string(path));
}

#[test]
fn an_operator_file_inside_the_evidence_directory_is_refused_with_no_call() {
    for inside in ["operator.json", "kept/deep/operator.json"] {
        let mut case = Case::new("operator-inside");
        let path = case.evidence.join(inside);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        let snapshot = case.scratch.0.join("snapshot");
        snapshot_at(&mut case, &snapshot);
        case.operator_at = Some(path);
        refused_with_no_call(&mut case, "the operator file", INSIDE);
    }

    let mut case = Case::new("operator-linked");
    let kept = case.evidence.join("kept");
    fs::create_dir(&kept).expect("the directory is made");
    let link = case.scratch.0.join("link");
    if !linked(&kept, &link) {
        return;
    }
    let snapshot = case.scratch.0.join("snapshot");
    snapshot_at(&mut case, &snapshot);
    case.operator_at = Some(link.join("operator.json"));
    refused_with_no_call(&mut case, "the operator file", INSIDE);
}

#[test]
fn a_snapshot_inside_the_evidence_directory_or_equal_to_it_is_refused_with_no_call() {
    let mut case = Case::new("snapshot-inside");
    let inside = case.evidence.join("snapshot");
    copy_snapshot(&case, &inside);
    snapshot_at(&mut case, &inside);
    refused_with_no_call(&mut case, "the snapshot", INSIDE);

    let mut case = Case::new("snapshot-relative");
    copy_snapshot(&case, &case.evidence.join("snapshot"));
    set(
        &mut case.operator,
        &["snapshot"],
        string("evidence/snapshot"),
    );
    refused_with_no_call(&mut case, "the snapshot", INSIDE);

    let mut case = Case::new("snapshot-equal");
    let evidence = case.evidence.clone();
    copy_snapshot(&case, &evidence);
    snapshot_at(&mut case, &evidence);
    refused_with_no_call(&mut case, "the snapshot", INSIDE);

    let mut case = Case::new("snapshot-linked");
    let inside = case.evidence.join("snapshot");
    copy_snapshot(&case, &inside);
    let link = case.scratch.0.join("link");
    if !linked(&inside, &link) {
        return;
    }
    snapshot_at(&mut case, &link);
    refused_with_no_call(&mut case, "the snapshot", INSIDE);
}

#[test]
fn an_input_named_through_a_link_inside_the_evidence_directory_is_refused_with_no_call() {
    let mut case = Case::new("snapshot-link-inside");
    let link = case.evidence.join("snapshot");
    if !linked(&case.scratch.0.join("snapshot"), &link) {
        return;
    }
    snapshot_at(&mut case, &link);
    refused_with_no_call(&mut case, "the snapshot", INSIDE);

    let mut case = Case::new("operator-link-inside");
    let away = case.scratch.0.join("away");
    fs::create_dir(&away).expect("the directory is made");
    let link = case.evidence.join("kept");
    if !linked(&away, &link) {
        return;
    }
    let snapshot = case.scratch.0.join("snapshot");
    snapshot_at(&mut case, &snapshot);
    case.operator_at = Some(link.join("operator.json"));
    refused_with_no_call(&mut case, "the operator file", INSIDE);
    assert!(
        away.join("operator.json").is_file(),
        "the file stands outside"
    );
}

#[test]
fn a_package_inside_the_evidence_directory_is_refused_unless_it_is_the_directory_s_copy() {
    let mut case = Case::new("package-inside");
    let filled = case.evidence.join("filled.json");
    fs::copy(&case.package, &filled).expect("the package is copied");
    case.package = filled;
    refused_with_no_call(&mut case, "the package", INSIDE);

    let mut case = Case::new("package-copy");
    case.package = case.evidence.join(COPY);
    assert_eq!(case.run(), 0, "{}", case.output());

    let mut case = Case::new("package-link-inside");
    let link = case.evidence.join("again");
    if !linked(&case.evidence, &link) {
        return;
    }
    case.package = link.join(COPY);
    refused_with_no_call(&mut case, "the package", INSIDE);

    let mut case = Case::new("package-link-outside");
    let link = case.scratch.0.join("link");
    assert!(linked(&case.evidence, &link));
    case.package = link.join(COPY);
    assert_eq!(case.run(), 0, "{}", case.output());

    let mut case = Case::new("package-link-other");
    let link = case.scratch.0.join("link");
    assert!(linked(&case.evidence, &link));
    fs::copy(&case.package, case.evidence.join("filled.json")).expect("the package is copied");
    case.package = link.join("filled.json");
    refused_with_no_call(&mut case, "the package", INSIDE);
}

#[test]
fn an_input_named_through_an_entry_of_the_evidence_directory_and_out_again_is_refused() {
    let deep = |case: &Case| {
        let deep = case.scratch.0.join("away/deep");
        fs::create_dir_all(&deep).expect("the directories are made");
        deep
    };
    let mut case = Case::new("operator-through");
    let entry = case.evidence.join("kept");
    if !linked(&deep(&case), &entry) {
        return;
    }
    let snapshot = case.scratch.0.join("snapshot");
    snapshot_at(&mut case, &snapshot);
    case.operator_at = Some(entry.join("../../operator.json"));
    refused_with_no_call(&mut case, "the operator file", THROUGH);
    assert!(case.scratch.0.join("operator.json").is_file());

    let mut case = Case::new("snapshot-through");
    let entry = case.evidence.join("kept");
    assert!(linked(&deep(&case), &entry));
    snapshot_at(&mut case, &entry.join("../../snapshot"));
    refused_with_no_call(&mut case, "the snapshot", THROUGH);

    let mut case = Case::new("package-through");
    let entry = case.evidence.join("kept");
    assert!(linked(&case.evidence, &entry));
    case.package = entry.join("..").join(COPY);
    refused_with_no_call(&mut case, "the package", INSIDE);

    let mut case = Case::new("record-through");
    let (path, review) = case.aborted_run();
    super::restoring::write_json(&path, &review);
    let entry = case.evidence.join("kept");
    assert!(linked(&deep(&case), &entry));
    let named = entry.join("../../reviewed.json");
    case.assert_restore_refused(Some(&named), &format!("the reviewed record{THROUGH}"));
    fs::remove_file(&entry).expect("the link is removed");
    assert_eq!(case.restore(Some(&path)), 0, "{}", case.output());
}

#[test]
fn a_snapshot_path_that_cannot_be_resolved_is_refused_with_no_call() {
    let mut case = Case::new("snapshot-loop");
    let (one, other) = (case.scratch.0.join("one"), case.scratch.0.join("other"));
    if !(linked(&other, &one) && linked(&one, &other)) {
        return;
    }
    snapshot_at(&mut case, &one);
    refused_with_no_call(
        &mut case,
        "the snapshot cannot be resolved: symlink loop from ",
        "",
    );
}

#[test]
fn the_place_is_checked_behind_the_entry_injection_and_ahead_of_the_probe() {
    let inside = |label: &str| {
        let mut case = Case::new(label);
        let snapshot = case.scratch.0.join("snapshot");
        snapshot_at(&mut case, &snapshot);
        case.operator_at = Some(case.evidence.join("operator.json"));
        case
    };
    let mut case = inside("injection-first");
    fs::create_dir(case.evidence.join("injection")).expect("the entry is made");
    refused_with_no_call(&mut case, "", " exists: a run's marks are written once");

    let mut case = inside("probe-behind");
    case.fail_once(libc::EOPNOTSUPP, |step| {
        matches!(step, Step::OpenUnnamed(_))
    });
    refused_with_no_call(&mut case, "the operator file", INSIDE);
}

#[test]
fn an_operator_file_and_a_snapshot_beside_the_evidence_directory_run_to_the_end() {
    let mut case = Case::new("beside");
    let beside = case.scratch.0.join("evidence-snapshot");
    fs::rename(case.scratch.0.join("snapshot"), &beside).expect("the snapshot is renamed");
    set(
        &mut case.operator,
        &["snapshot"],
        string("evidence-snapshot"),
    );
    case.operator_at = Some(case.evidence.join("../evidence-operator.json"));
    assert_eq!(case.run(), 0, "{}", case.output());
    assert!(case.scratch.0.join("evidence-operator.json").is_file());
    assert!(
        case.evidence.join("injection/stopped.json").is_file(),
        "{}",
        case.output()
    );
}
