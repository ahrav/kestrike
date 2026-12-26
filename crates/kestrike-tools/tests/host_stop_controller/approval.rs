//! Each approval authorizes one invocation of `run` in the evidence directory it names beside the
//! operator file.

use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::rc::Rc;

use kestrike_tools::gameday::FILE_LIMIT;
use kestrike_tools::host_stop::{gd2_of, read_operator};
use kestrike_tools::json::{Text, Value};

use super::plane::{CALLER, STATUS};
use super::steps::{Step, errno, links, syncs};
use super::{COPY, Case, guardrails, listing, member, set, spent, spent_line, text_of};
use crate::host_stop_support::{START, met, remove, value};

fn aborted_ahead_of_the_stop(label: &str) -> Case {
    let mut case = Case::new(label);
    case.plane.borrow_mut().flip("gd2-guardrail-3", "ALARM");
    case.assert_aborted(
        "guardrail",
        &["roles", "abort"],
        Some(&guardrails()[2]),
        None,
    );
    assert!(case.stops().is_empty(), "{}", case.output());
    case
}

fn recorded(label: &str) -> Case {
    let mut case = Case::new(label);
    for (bound, seconds) in [("observe_seconds", "10"), ("deadline_seconds", "100")] {
        set(&mut case.operator, &[bound], value(seconds));
    }
    assert_eq!(case.run(), 0, "{}", case.output());
    case.start_target(0);
    assert_eq!(case.restore(None), 0, "{}", case.output());
    case
}

fn refused_again(case: &mut Case, evidence: &Path) -> String {
    let (calls, printed) = (case.log().len(), case.output().len());
    let code = case.run_with(evidence.as_os_str().to_owned());
    let output = case.output();
    assert_eq!(code, 2, "{output}");
    assert_eq!(
        case.log().len(),
        calls,
        "a refused run makes no call: {output}"
    );
    assert_eq!(listing(evidence), [COPY], "{output}");
    output[printed..].to_owned()
}

#[test]
fn a_second_run_under_one_approval_in_another_directory_is_refused() {
    for mut case in [
        aborted_ahead_of_the_stop("approval-other-aborted"),
        recorded("approval-other-recorded"),
    ] {
        let other = case.scratch.0.join("evidence-2");
        fs::create_dir(&other).expect("the second directory is made");
        fs::copy(case.evidence.join(COPY), other.join(COPY)).expect("the copy is made");
        let line = refused_again(&mut case, &other);
        assert_eq!(
            line,
            format!(
                "host-stop-controller: refused: the approval names the evidence directory {}, and \
                 {} is no such directory or another one; nothing written\n",
                case.scratch.0.join("evidence").display(),
                other.display()
            )
        );
    }
}

#[test]
fn the_evidence_directory_removed_and_made_again_admits_no_second_run() {
    for mut case in [
        aborted_ahead_of_the_stop("approval-reset-aborted"),
        recorded("approval-reset-recorded"),
    ] {
        let first = case.scratch.0.join("evidence-first");
        fs::rename(&case.evidence, &first).expect("the first directory is moved away");
        fs::create_dir(&case.evidence).expect("the directory is made again");
        fs::copy(first.join(COPY), case.evidence.join(COPY)).expect("the copy is made");
        let evidence = case.evidence.clone();
        assert_eq!(refused_again(&mut case, &evidence), spent_line(&case));
    }
}

#[test]
fn the_spent_mark_holds_the_approval_and_stands_ahead_of_the_roles_mark() {
    let mut case = Case::new("approval-unspent");
    case.plane.borrow_mut().arn = "arn:another".to_owned();
    case.assert_refused(&[CALLER], "the caller is arn:another, not ");
    assert!(
        !spent(&case).exists(),
        "a refusal ahead of injection/ spends nothing"
    );
    let identity = text_of(&case.operator, "identity");
    case.plane.borrow_mut().arn = identity;
    assert_eq!(
        case.run(),
        0,
        "the same approval admits the run: {}",
        case.output()
    );
    assert!(spent(&case).exists(), "a recorded run spends the approval");

    let mut case = Case::new("approval-spent");
    let (mark, stood) = (spent(&case), Rc::new(Cell::new(None)));
    let (at_roles, seen) = (mark.clone(), Rc::clone(&stood));
    case.plant(Box::new(move |_, step| {
        if links(step, "roles.json") {
            seen.set(Some(at_roles.exists()));
        }
        None
    }));
    case.plane.borrow_mut().flip("gd2-guardrail-3", "ALARM");
    case.assert_aborted(
        "guardrail",
        &["roles", "abort"],
        Some(&guardrails()[2]),
        None,
    );
    assert_eq!(
        stood.get(),
        Some(true),
        "the spent mark stands at the roles mark's link"
    );
    let written = value(&fs::read_to_string(&mark).expect("the spent mark reads"));
    let Value::Object(fields) = &written else {
        panic!("the spent mark is an object")
    };
    let keys: Vec<String> = fields.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(
        keys,
        [
            "approver",
            "evidence",
            "instance",
            "not_after",
            "package_sha256",
            "time"
        ]
    );
    let approval = member(&case.operator, "approval");
    for key in [
        "approver",
        "package_sha256",
        "instance",
        "not_after",
        "evidence",
    ] {
        assert_eq!(member(&written, key), member(approval, key), "{key}");
    }
    let Value::Float(at) = member(&written, "time") else {
        panic!("the spent mark's time is a wall reading")
    };
    assert!(START <= *at && *at <= case.plane.borrow().wall(), "{at}");
}

#[test]
fn a_spent_mark_that_cannot_be_looked_up_or_linked_ends_the_run_before_the_roles_mark() {
    let mut case = Case::new("approval-lookup");
    let mark = spent(&case);
    case.fail_once(
        libc::EACCES,
        |step| matches!(step, Step::Lstat(path) if path.ends_with("evidence.spent")),
    );
    case.assert_refused(
        &[],
        &format!(
            "{} cannot be looked up, so whether the approval is spent is unknown: Permission denied",
            mark.display()
        ),
    );

    let mut case = Case::new("approval-link");
    case.fail_once(libc::EIO, |step| links(step, "evidence.spent"));
    case.assert_refused(
        &[CALLER, STATUS],
        &format!(
            "Refusal: the approval's spent mark {0} is not known to stand synced, so no run starts \
             under the approval: Input/output error before roles.json stood; {1} is removed; \
             nothing written",
            spent(&case).display(),
            case.evidence.join("injection").display()
        ),
    );
    assert!(case.stops().is_empty(), "{}", case.output());
    assert!(!spent(&case).exists(), "a link that failed left no mark");
}

fn fail_the_sync_behind_the_spent_marks_link(case: &Case) {
    let (mut linked, mut failed) = (false, false);
    case.plant(Box::new(move |_, step| {
        if links(step, "evidence.spent") {
            linked = true;
        } else if linked && !failed && syncs(step) {
            failed = true;
            return Some(errno(libc::EIO));
        }
        None
    }));
}

#[test]
fn each_end_of_the_spent_marks_write_names_what_stands() {
    let mut case = Case::new("approval-taken");
    let (mark, mut taken) = (spent(&case), false);
    case.plant(Box::new(move |_, step| {
        if !taken && links(step, "evidence.spent") {
            taken = true;
            fs::write(&mark, b"another run's mark\n").expect("the name is taken");
        }
        None
    }));
    case.assert_refused(
        &[CALLER, STATUS],
        "Refusal: the approval admits no run: an entry stands at ",
    );
    assert!(case.stderr().ends_with(" is removed; nothing written\n"));
    assert!(case.stops().is_empty(), "{}", case.output());

    let mut case = Case::new("approval-stands");
    fail_the_sync_behind_the_spent_marks_link(&case);
    case.fail_once(
        libc::EACCES,
        |step| matches!(step, Step::Unlink(name) if *name == "evidence.spent"),
    );
    let may_be = format!(
        "; the approval may be spent by {}, and where that mark stands another run needs the \
         owner's new approval\n",
        spent(&case).display()
    );
    case.assert_refused(
        &[CALLER, STATUS],
        " is removed; the approval may be spent by ",
    );
    assert!(case.stderr().ends_with(&may_be), "{}", case.stderr());
    assert!(spent(&case).exists() && case.stops().is_empty());

    let mut case = Case::new("approval-removed");
    fail_the_sync_behind_the_spent_marks_link(&case);
    case.assert_refused(
        &[CALLER, STATUS],
        "so the mark is removed: Input/output error",
    );
    assert!(
        case.stderr().ends_with(" is removed; nothing written\n"),
        "{}",
        case.stderr()
    );
    assert!(!spent(&case).exists(), "the mark's removal was synced");
    assert_eq!(
        case.run(),
        0,
        "the approval admits its run: {}",
        case.output()
    );

    let mut case = Case::new("approval-panic");
    let mut linked = false;
    case.plant(Box::new(move |_, step| {
        if links(step, "evidence.spent") {
            linked = true;
        } else if linked && syncs(step) {
            linked = false;
            panic!("a planted panic behind the spent mark's link");
        }
        None
    }));
    let code = case.run();
    assert_eq!(code, 2, "{}", case.output());
    let may_be = format!(
        "; the approval may be spent by {}, and where that mark stands another run needs the \
         owner's new approval\n",
        spent(&case).display()
    );
    assert!(case.stderr().ends_with(&may_be), "{}", case.stderr());
    assert!(spent(&case).exists() && case.stops().is_empty());
    assert_eq!(listing(&case.evidence), [COPY], "{}", case.output());
}

#[test]
fn an_operator_path_through_a_link_and_a_parent_step_finds_the_spent_mark_beside_the_file() {
    let mut case = Case::new("approval-alias");
    let top = case.scratch.0.clone();
    let home = top.join("op");
    fs::create_dir_all(home.join("sub")).expect("the operator file's directory is made");
    std::os::unix::fs::symlink(home.join("sub"), top.join("lnk")).expect("the link is made");
    let snapshot = top.join("snapshot");
    let snapshot = snapshot.to_str().expect("a scratch path is UTF-8");
    set(
        &mut case.operator,
        &["snapshot"],
        Value::String(Text::from(snapshot)),
    );
    case.operator_at = Some(home.join("operator.json"));
    let first = home.join("evidence");
    fs::create_dir(&first).expect("the approved directory is made");
    fs::copy(case.evidence.join(COPY), first.join(COPY)).expect("the copy is made");
    let second = std::mem::replace(&mut case.evidence, first.clone());
    case.plane.borrow_mut().evidence = first;
    case.plane.borrow_mut().flip("gd2-guardrail-3", "ALARM");
    case.assert_aborted(
        "guardrail",
        &["roles", "abort"],
        Some(&guardrails()[2]),
        None,
    );
    assert!(home.join("evidence.spent").exists(), "{}", case.output());
    case.plane.borrow_mut().flip("gd2-guardrail-3", "OK");
    case.operator_at = Some(top.join("lnk/../operator.json"));
    let line = refused_again(&mut case, &second);
    assert!(
        line.contains("the approval names the evidence directory "),
        "{line}"
    );
    assert!(case.stops().is_empty(), "{}", case.output());
    assert!(!top.join("evidence.spent").exists(), "{}", case.output());
}

#[test]
fn a_run_writes_in_the_evidence_directory_it_compared_with_the_approval() {
    let mut case = Case::new("approval-held-root");
    let top = case.scratch.0.clone();
    let other = top.join("other");
    fs::create_dir_all(other.join("evidence")).expect("another directory is made");
    fs::copy(case.evidence.join(COPY), other.join("evidence").join(COPY))
        .expect("the copy is made");
    let alias = top.join("alias");
    std::os::unix::fs::symlink(&top, &alias).expect("the link is made");
    let (link, to) = (alias.clone(), other.clone());
    let mut moved = false;
    case.plant(Box::new(move |_, step| {
        if !moved && matches!(step, Step::Mkdir(_)) {
            moved = true;
            fs::remove_file(&link).expect("the link is removed");
            std::os::unix::fs::symlink(&to, &link).expect("the link names another directory");
        }
        None
    }));
    let code = case.run_with(alias.join("evidence").into_os_string());
    assert_eq!(code, 0, "{}", case.output());
    assert_eq!(
        listing(&other.join("evidence")),
        [COPY],
        "{}",
        case.output()
    );
    let marks: Vec<String> = case.marks().into_keys().collect();
    assert_eq!(marks, ["roles", "stop", "stopped"], "{}", case.output());
    assert!(spent(&case).exists(), "{}", case.output());
}

#[test]
fn the_spent_mark_is_written_in_the_directory_its_absence_was_read_in() {
    let mut case = Case::new("approval-held-operator");
    let top = case.scratch.0.clone();
    let (home, moved) = (top.join("op-a"), top.join("op-b"));
    let first = home.join("evidence");
    fs::create_dir_all(&first).expect("the approved directory is made");
    fs::copy(case.evidence.join(COPY), first.join(COPY)).expect("the copy is made");
    let snapshot = top.join("snapshot");
    let snapshot = snapshot.to_str().expect("a scratch path is UTF-8");
    set(
        &mut case.operator,
        &["snapshot"],
        Value::String(Text::from(snapshot)),
    );
    case.operator_at = Some(home.join("operator.json"));
    case.evidence = first.clone();
    case.plane.borrow_mut().evidence = first;
    let (from, to) = (home.clone(), moved.clone());
    let mut swapped = false;
    case.plant(Box::new(move |_, step| {
        if !swapped && matches!(step, Step::TryLock(_)) {
            swapped = true;
            fs::rename(&from, &to).expect("the operator file's directory is moved away");
            fs::create_dir(&from).expect("another directory takes its name");
        }
        None
    }));
    let code = case.run();
    assert_eq!(code, 0, "{}", case.output());
    assert!(listing(&home).is_empty(), "{:?}", listing(&home));
    assert!(moved.join("evidence.spent").exists(), "{}", case.output());
    for mark in ["roles.json", "stop.json", "stopped.json"] {
        let at = moved.join("evidence/injection").join(mark);
        assert!(at.exists(), "{}: {}", at.display(), case.output());
    }
}

#[test]
fn the_approvals_evidence_is_one_plain_directory_name() {
    let catalog = met();
    let gd2 = gd2_of(&catalog).expect("GD-2 is the one written for");
    let read = |case: &mut Case, name: Option<&str>| {
        match name {
            Some(name) => set(
                &mut case.operator,
                &["approval", "evidence"],
                Value::String(Text::from(name)),
            ),
            None => drop(remove(&mut case.operator, &["approval", "evidence"])),
        }
        read_operator(&case.write_operator(), &gd2, FILE_LIMIT)
            .map(|operator| operator.approval().evidence().to_string())
            .map_err(|refusal| refusal.message().to_string())
    };
    let mut case = Case::new("approval-name");
    let longest = "a".repeat(64);
    for name in [
        "evidence",
        "2026-12-26.run_1",
        "spent",
        "day2.spent.b",
        longest.as_str(),
    ] {
        assert_eq!(read(&mut case, Some(name)), Ok(name.to_owned()), "{name}");
    }
    assert_eq!(
        read(&mut case, Some("day2.spent")),
        Err(
            "approval evidence 'day2.spent' ends in '.spent', the ending of an approval's spent \
             mark"
                .to_owned()
        )
    );
    let longer = "a".repeat(65);
    assert_eq!(
        read(&mut case, Some("")),
        Err("the operator file approval evidence is no name of the layout: ''".to_owned())
    );
    for name in [
        "a/b",
        "..",
        ".hidden",
        "-x",
        "/abs",
        "a b",
        "caf\u{e9}",
        longer.as_str(),
    ] {
        let refused = format!(
            "approval evidence {} is no directory name of 1 to 64 ASCII letters, digits, '.', '_' \
             and '-' that starts with a letter or a digit",
            Text::from(name).repr()
        );
        assert_eq!(read(&mut case, Some(name)), Err(refused), "{name:?}");
    }
    let missing = read(&mut case, None).expect_err("an approval with no evidence is refused");
    assert!(missing.contains("'evidence'"), "{missing}");
}
