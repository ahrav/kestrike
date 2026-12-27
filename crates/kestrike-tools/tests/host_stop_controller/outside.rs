//! The judge reserves the evidence directory for its prescribed layout, so `run` requires the
//! operator file, the snapshot and any package other than the directory's `package.json` to
//! resolve outside it.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::plane::string;
use super::steps::Step;
use super::{CHILD, COPY, Case, child, listing, set, started_again};
use crate::host_stop_support::{linked, scratch};

const INSIDE: &str = " lies inside the evidence directory, where the judge admits no file outside \
                      its layout; keep it outside";
const THROUGH: &str = " is named by a path that leads through an entry of the evidence directory, \
                       where the judge admits no entry outside its layout; name it by a path \
                       that stays outside, and remove that entry where the judge's layout does \
                       not hold it";
const WORKING: &str = " is named by a relative path, and the working directory lies below the \
                       evidence directory; name it by an absolute path, or run the command from \
                       a directory outside the evidence directory";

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
fn a_snapshot_path_longer_than_the_system_opens_is_refused_with_no_call() {
    let mut case = Case::new("snapshot-long");
    let snapshot = case.scratch.0.join("snapshot");
    let name = snapshot.to_str().expect("a case's path is UTF-8");
    let filler = 4096 - name.len();
    let steps = "./".repeat(filler / 2) + &"/".repeat(filler % 2);
    let long = format!("/{steps}{}", &name[1..]);
    assert_eq!(long.len(), 4096);
    set(&mut case.operator, &["snapshot"], string(&long));
    refused_with_no_call(
        &mut case,
        "the snapshot has a path of 4096 bytes, and the system opens a path of at most 4095 bytes",
        "",
    );
}

fn written_in(directory: &Path, bytes: usize) -> String {
    let name = directory.to_str().expect("a case's path is UTF-8");
    let filler = bytes - name.len();
    let steps = "./".repeat(filler / 2) + &"/".repeat(filler % 2);
    let long = format!("/{steps}{}", &name[1..]);
    assert_eq!(long.len(), bytes);
    long
}

fn nested_to(top: &Path, bytes: usize) -> PathBuf {
    let mut path = top.to_path_buf();
    fs::create_dir(&path).expect("the top directory is made");
    loop {
        let left = bytes - path.as_os_str().len();
        if left == 0 {
            return path;
        }
        let name = if left == 202 {
            100
        } else {
            (left - 1).min(200)
        };
        path.push("d".repeat(name));
        fs::create_dir(&path).expect("the directory is made");
    }
}

fn hops_to(from: &Path, deep: &Path) -> Option<PathBuf> {
    let (mut at, mut short) = (from.to_path_buf(), from.to_path_buf());
    while at != deep {
        let mut hop = PathBuf::new();
        for name in deep.strip_prefix(&at).expect("a directory below").iter() {
            if hop.as_os_str().len() + name.len() >= 1000 {
                break;
            }
            hop.push(name);
        }
        if !linked(&hop, &at.join("hop")) {
            return None;
        }
        at.push(&hop);
        short.push("hop");
    }
    Some(short)
}

#[test]
fn an_operator_file_behind_a_link_whose_lookup_fails_for_its_length_is_refused_with_no_call() {
    let mut case = Case::new("operator-long-link");
    let deep = nested_to(&case.scratch.0.join("deep"), 4094);
    let Some(short) = hops_to(&case.scratch.0, &deep) else {
        return;
    };
    let kept = case.evidence.join("kept");
    fs::create_dir(&kept).expect("the entry is made");
    assert!(linked(&kept, &short.join("in")));
    let error = fs::symlink_metadata(deep.join("in")).expect_err("a path of 4097 bytes");
    assert_eq!(
        error.raw_os_error(),
        Some(libc::ENAMETOOLONG),
        "premise: the lookup of the link by its resolved path fails for its length"
    );
    let snapshot = case.scratch.0.join("snapshot");
    snapshot_at(&mut case, &snapshot);
    let named = short.join("in/operator.json");
    case.operator_at = Some(named.clone());
    case.write_operator();
    let entry = |path: &Path| {
        let status = fs::metadata(path).expect("the system opens the path");
        (status.dev(), status.ino())
    };
    assert_eq!(
        entry(&named),
        entry(&kept.join("operator.json")),
        "premise: the system opens a file inside the evidence directory"
    );
    refused_with_no_call(
        &mut case,
        "the operator file's directory cannot be resolved: ",
        "",
    );
}

#[test]
fn an_evidence_directory_written_in_more_bytes_than_the_system_opens_restores() {
    let mut case = Case::new("evidence-long");
    let (path, review) = case.aborted_run();
    super::restoring::write_json(&path, &review);
    let long = written_in(&case.evidence, 4096);
    assert_eq!(
        case.restore_at(Path::new(&long), Some(&path)),
        0,
        "{}",
        case.output()
    );
    assert!(case.marks().contains_key("restoration"));
}

#[test]
fn a_sealed_evidence_directory_written_in_more_bytes_than_the_system_opens_restores() {
    let (mut case, root) = super::sealed_marks::sealed_abort("evidence-long-sealed");
    let path = case.scratch.0.join("reviewed.json");
    super::restoring::write_json(&path, &case.review());
    let long = written_in(&root, 4096);
    assert_eq!(
        case.restore_at(Path::new(&long), Some(&path)),
        0,
        "{}",
        case.output()
    );
    let marks = super::sealing::marks_in(&root);
    assert!(marks.contains(&"restoration.json".to_owned()), "{marks:?}");
}

const BELOW: &str = "outside::a_relative_input_named_from_a_working_directory_below_the_evidence_directory_is_refused";

#[test]
fn a_relative_input_named_from_a_working_directory_below_the_evidence_directory_is_refused() {
    if started_again(CHILD).is_none() {
        let place = scratch("relative-below-child");
        let (status, shown) = child(BELOW, &place.0, &[]);
        assert!(status.success(), "{shown}");
        assert!(shown.contains("1 passed"), "{shown}");
        return;
    }
    let below = |case: &Case| {
        let kept = case.evidence.join("kept");
        fs::create_dir(&kept).expect("the entry is made");
        std::env::set_current_dir(&kept).expect("the working directory is the entry");
        kept
    };
    let mut case = Case::new("operator-below");
    below(&case);
    let snapshot = case.scratch.0.join("snapshot");
    snapshot_at(&mut case, &snapshot);
    case.operator_at = Some(PathBuf::from("../../operator.json"));
    refused_with_no_call(&mut case, "the operator file", WORKING);
    assert!(case.scratch.0.join("operator.json").is_file());

    let mut case = Case::new("package-below");
    below(&case);
    case.package = PathBuf::from("../../package.json");
    assert!(case.scratch.0.join("package.json").is_file());
    refused_with_no_call(&mut case, "the package", WORKING);

    let mut case = Case::new("copy-below");
    below(&case);
    case.package = PathBuf::from("../package.json");
    refused_with_no_call(&mut case, "the package", WORKING);
    case.package = case.evidence.join(COPY);
    assert_eq!(case.run(), 0, "{}", case.output());

    let mut case = Case::new("inside-below");
    below(&case);
    let snapshot = case.scratch.0.join("snapshot");
    snapshot_at(&mut case, &snapshot);
    case.operator_at = Some(PathBuf::from("operator.json"));
    refused_with_no_call(&mut case, "the operator file", INSIDE);
    assert!(case.evidence.join("kept/operator.json").is_file());

    let mut case = Case::new("record-below");
    let (path, review) = case.aborted_run();
    super::restoring::write_json(&path, &review);
    let kept = below(&case);
    let named = Path::new("../../reviewed.json");
    case.assert_restore_refused(Some(named), &format!("the reviewed record{WORKING}"));
    std::env::set_current_dir(&case.evidence).expect("the working directory is the evidence");
    fs::remove_dir(&kept).expect("the entry is removed");
    let named = Path::new("../reviewed.json");
    assert_eq!(case.restore(Some(named)), 0, "{}", case.output());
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
