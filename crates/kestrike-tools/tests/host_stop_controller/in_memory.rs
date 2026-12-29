//! tmpfs and ramfs keep their files in memory, so `run` requires an evidence directory on another
//! file system before it makes a call.

use std::cell::RefCell;
use std::fs;
use std::rc::Rc;

use super::outside::refused_with_no_call;
use super::plane::{CALLER, STATUS};
use super::steps::{Step, errno};
use super::{COPY, Case};

const TMPFS: u32 = 0x0102_1994;
const RAMFS: u32 = 0x8584_58f6;
const OVERLAYFS: u32 = 0x794c_7630;
const EXT4: u32 = 0xef53;

fn in_memory(case: &Case, name: &str) -> String {
    format!(
        "{} is on {name}, which keeps its files in memory, so a restart of the host would lose the \
         run's marks; keep the evidence directory on a disk file system",
        case.evidence.display()
    )
}

#[test]
fn an_evidence_directory_on_tmpfs_or_ramfs_is_refused_with_no_call() {
    for (kind, name) in [(TMPFS, "tmpfs"), (RAMFS, "ramfs")] {
        let mut case = Case::new("in-memory");
        case.kind.set(Some(kind));
        let read = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&read);
        case.plant(Box::new(move |_, step| {
            if let Step::FileSystem(path) = step {
                seen.borrow_mut().push(path.clone());
            }
            None
        }));
        let sentence = in_memory(&case, name);
        refused_with_no_call(&mut case, &sentence, "");
        let evidence = fs::canonicalize(&case.evidence).expect("the directory resolves");
        assert_eq!(*read.borrow(), [evidence], "{name}");
    }
}

#[test]
fn an_evidence_directory_whose_file_system_is_unread_is_refused_with_no_call() {
    let unread = |case: &Case, reason: &str| {
        format!(
            "{}'s file system cannot be read, so whether the run's marks would hold across a \
             restart of the host is unknown: {reason}",
            case.evidence.display()
        )
    };
    let mut case = Case::new("statfs-fails");
    case.fail_once(libc::EIO, |step| matches!(step, Step::FileSystem(_)));
    let sentence = unread(&case, "Input/output error");
    refused_with_no_call(&mut case, &sentence, "");

    let mut case = Case::new("open-fails");
    case.fail_once(libc::EACCES, |step| matches!(step, Step::OpenDirectory));
    let sentence = unread(&case, "Permission denied");
    refused_with_no_call(&mut case, &sentence, "");
}

#[test]
fn the_locked_directory_is_read_again_ahead_of_the_roles_mark() {
    let rows: [(Option<u32>, Option<i32>, &str); 3] = [
        (
            Some(TMPFS),
            None,
            " is on tmpfs, which keeps its files in memory",
        ),
        (
            Some(RAMFS),
            None,
            " is on ramfs, which keeps its files in memory",
        ),
        (
            None,
            Some(libc::EIO),
            "'s file system cannot be read, so whether the run's marks would hold across a \
             restart of the host is unknown: Input/output error",
        ),
    ];
    for (second, failure, reason) in rows {
        let mut case = Case::new("second-read");
        let kind = Rc::clone(&case.kind);
        let read = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&read);
        case.plant(Box::new(move |_, step| {
            let Step::FileSystem(path) = step else {
                return None;
            };
            seen.borrow_mut().push(path.clone());
            if seen.borrow().len() < 3 {
                return None;
            }
            kind.set(second);
            failure.map(errno)
        }));
        let injection = case.evidence.join("injection");
        let sentence = format!("refused: Refusal: {}{reason}", injection.display());
        case.assert_refused(&[CALLER, STATUS], &sentence);
        let removed = format!(
            " before roles.json stood; {} is removed; nothing written\n",
            injection.display()
        );
        assert!(case.stderr().ends_with(&removed), "{}", case.stderr());
        let evidence = fs::canonicalize(&case.evidence).expect("the directory resolves");
        let beside = fs::canonicalize(&case.scratch.0).expect("the directory resolves");
        assert_eq!(
            *read.borrow(),
            [evidence.clone(), beside, evidence.join("injection")]
        );
    }
}

#[test]
fn an_operator_directory_on_tmpfs_or_with_an_unread_file_system_is_refused_with_no_call() {
    let rows: [(Option<u32>, Option<i32>, &str); 3] = [
        (
            Some(TMPFS),
            None,
            " is on tmpfs, which keeps its files in memory, so a restart of the host would lose \
             the approval's spent mark; keep the operator file's directory on a disk file system",
        ),
        (
            Some(RAMFS),
            None,
            " is on ramfs, which keeps its files in memory, so a restart of the host would lose \
             the approval's spent mark; keep the operator file's directory on a disk file system",
        ),
        (
            None,
            Some(libc::EIO),
            "'s file system cannot be read, so whether the approval's spent mark would hold \
             across a restart of the host is unknown: Input/output error",
        ),
    ];
    for (second, failure, reason) in rows {
        let mut case = Case::new("operator-in-memory");
        let kind = Rc::clone(&case.kind);
        let mut reads = 0;
        case.plant(Box::new(move |_, step| {
            if !matches!(step, Step::FileSystem(_)) {
                return None;
            }
            reads += 1;
            if reads != 2 {
                return None;
            }
            kind.set(second);
            failure.map(errno)
        }));
        let beside = fs::canonicalize(&case.scratch.0).expect("the directory resolves");
        let sentence = format!("{}{reason}", beside.display());
        refused_with_no_call(&mut case, &sentence, "");
        assert!(!case.scratch.0.join("evidence.spent").exists(), "{reason}");
    }
}

#[test]
fn an_operator_directory_that_takes_no_unnamed_file_is_refused_with_no_call() {
    let mut case = Case::new("operator-probe");
    case.fail_once(
        libc::EOPNOTSUPP,
        |step| matches!(step, Step::OpenUnnamed(path) if path.starts_with("/proc/self/fd")),
    );
    let beside = fs::canonicalize(&case.scratch.0).expect("the directory resolves");
    let sentence = format!(
        "{} takes no unnamed file, so no mark can be written there: Operation not supported",
        beside.display()
    );
    refused_with_no_call(&mut case, &sentence, "");
}

#[test]
fn an_evidence_directory_on_overlayfs_or_a_disk_file_system_runs_to_the_end() {
    for kind in [OVERLAYFS, EXT4, TMPFS + 1, RAMFS - 1] {
        let mut case = Case::new("on-disk");
        case.kind.set(Some(kind));
        assert_eq!(case.run(), 0, "{kind:#x}: {}", case.output());
    }
}

#[test]
fn the_file_system_is_read_behind_the_probe_and_ahead_of_the_packages_copy() {
    let mut case = Case::new("probe-first");
    case.kind.set(Some(TMPFS));
    case.fail_once(libc::EOPNOTSUPP, |step| {
        matches!(step, Step::OpenUnnamed(_))
    });
    refused_with_no_call(
        &mut case,
        "",
        " takes no unnamed file, so no mark can be written there: Operation not supported",
    );

    let mut case = Case::new("copy-behind");
    case.kind.set(Some(TMPFS));
    fs::write(case.evidence.join(COPY), b"{}").expect("the copy is rewritten");
    let sentence = in_memory(&case, "tmpfs");
    refused_with_no_call(&mut case, &sentence, "");

    let mut case = Case::new("copy-refused");
    fs::write(case.evidence.join(COPY), b"{}").expect("the copy is rewritten");
    refused_with_no_call(
        &mut case,
        "",
        " holds other bytes than --package, so the judge would refuse the run's evidence",
    );
}

#[test]
fn restore_and_seal_read_no_file_system_type() {
    let mut case = Case::new("made-before");
    assert_eq!(case.run(), 0, "{}", case.output());
    case.kind.set(Some(TMPFS));
    case.plant(Box::new(|_, step| {
        assert!(
            !matches!(step, Step::FileSystem(_)),
            "restore and seal read the file system's type"
        );
        None
    }));
    case.restore_after_the_run_window(0);
    case.judge();
}
