use std::ffi::OsString;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

use super::run;
use crate::paths::tests::Scratch;

fn renamed(from: &Path, to: &Path) -> u8 {
    run(Path::new("."), &[OsString::from(from), OsString::from(to)])
}

#[test]
fn a_vacant_name_takes_the_file_and_the_source_name_is_gone() {
    let scratch = Scratch::new("rename-noreplace-vacant");
    let (from, to) = (scratch.0.join("staged"), scratch.0.join("copy"));
    std::fs::write(&from, "staged").unwrap();
    let inode = std::fs::metadata(&from).unwrap().ino();
    assert_eq!(renamed(&from, &to), 0);
    assert!(!from.exists() && !from.is_symlink());
    assert_eq!(std::fs::metadata(&to).unwrap().ino(), inode);
}

#[test]
fn an_entry_at_the_name_stands_and_the_source_stays() {
    let scratch = Scratch::new("rename-noreplace-occupied");
    let from = scratch.0.join("staged");
    std::fs::write(&from, "staged").unwrap();
    let file = scratch.0.join("file");
    std::fs::write(&file, "other").unwrap();
    let dangling = scratch.0.join("dangling");
    std::os::unix::fs::symlink("nowhere", &dangling).unwrap();
    let linked = scratch.0.join("linked");
    std::fs::hard_link(&from, &linked).unwrap();
    assert_eq!(renamed(&from, &file), 1, "another file");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "other");
    assert_eq!(renamed(&from, &dangling), 1, "a dangling link");
    assert_eq!(std::fs::read_link(&dangling).unwrap(), Path::new("nowhere"));
    assert_eq!(renamed(&from, &linked), 1, "a second name of the same file");
    for name in [&from, &linked] {
        assert_eq!(std::fs::read_to_string(name).unwrap(), "staged", "{name:?}");
    }
}

const APART: [&str; 3] = ["/dev/shm", "/tmp", "/var/tmp"];

const REFUSALS: [io::ErrorKind; 2] = [
    io::ErrorKind::PermissionDenied,
    io::ErrorKind::ReadOnlyFilesystem,
];

/// `absent` treats a dangling final symlink as present and returns true only for `NotFound`.
fn absent(path: &Path) -> bool {
    matches!(std::fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

/// `apart` tries candidates on devices other than `near` in input order until [`Scratch::tried`]
/// succeeds. On success, `apart` returns one diagnostic per skipped candidate.
///
/// # Errors
///
/// `apart` returns a candidate's status error, prefixed with the candidate's path, unless the error's
/// kind is `NotFound`.
fn apart(candidates: &[&Path], near: u64) -> io::Result<(Option<Scratch>, Vec<String>)> {
    apart_by(candidates, near, |candidate| {
        Scratch::tried(candidate, "rename-noreplace-apart")
    })
}

fn apart_by(
    candidates: &[&Path],
    near: u64,
    tried: impl Fn(&Path) -> io::Result<Scratch>,
) -> io::Result<(Option<Scratch>, Vec<String>)> {
    let mut passed = Vec::new();
    for candidate in candidates {
        let shown = candidate.display();
        let far = match std::fs::metadata(candidate) {
            Ok(status) => status.dev(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                passed.push(format!("{shown} is absent"));
                continue;
            }
            Err(error) => return Err(io::Error::new(error.kind(), format!("{shown}: {error}"))),
        };
        if far == near {
            passed.push(format!(
                "{shown} lies on the scratch directory's file system"
            ));
            continue;
        }
        match tried(candidate) {
            Ok(made) => return Ok((Some(made), passed)),
            Err(refusal) if REFUSALS.contains(&refusal.kind()) => {
                passed.push(format!("{shown} admits no scratch directory: {refusal}"));
            }
            Err(error) => return Err(io::Error::new(error.kind(), format!("{shown}: {error}"))),
        }
    }
    Ok((None, passed))
}

/// The cross-file-system check requires a scratch directory on a second device. The missing-source and
/// usage checks run regardless of second-device availability.
#[test]
fn a_rename_the_kernel_refuses_moves_nothing() {
    let scratch = Scratch::new("rename-noreplace-refused");
    let from = scratch.0.join("staged");
    std::fs::write(&from, "staged").unwrap();
    let device = |path: &Path| std::fs::metadata(path).map(|status| status.dev());
    let near = device(&scratch.0).expect("the scratch directory's device");
    let (other, passed) =
        apart(&APART.map(Path::new), near).unwrap_or_else(|error| panic!("{error}"));
    if let Some(other) = other {
        let far = device(&other.0).expect("the made directory's device");
        assert_ne!(far, near, "a second file system");
        let to = other.0.join("copy");
        assert_eq!(renamed(&from, &to), 2, "a rename across file systems");
        assert!(absent(&to), "no copy stands at the name");
    } else {
        let passed = passed.join("; ");
        assert!(
            std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
            "not run where KESTRIKE_REQUIRE_BODY requires the case's body: the rename across \
             file systems; {passed}"
        );
        eprintln!("not run: the rename across file systems; {passed}");
    }
    assert_eq!(std::fs::read_to_string(&from).unwrap(), "staged");
    let to = scratch.0.join("copy");
    assert_eq!(renamed(&scratch.0.join("absent"), &to), 2);
    assert!(absent(&to), "no entry stands at the name");
    assert_eq!(run(Path::new("."), &[OsString::from("one")]), 2, "usage");
}

#[test]
fn a_candidate_whose_status_read_fails_is_an_error_and_an_absent_one_is_passed_over() {
    let scratch = Scratch::new("rename-noreplace-unread");
    let file = scratch.0.join("file");
    std::fs::write(&file, "file").unwrap();
    let (none, below) = (scratch.0.join("none"), file.join("below"));
    let near = std::fs::metadata(&scratch.0).unwrap().dev();
    let (made, passed) = apart(&[&none], near).unwrap();
    assert!(made.is_none());
    assert_eq!(passed, [format!("{} is absent", none.display())]);
    let Err(error) = apart(&[&none, &below], near) else {
        panic!("a status error is no absent candidate");
    };
    assert_eq!(error.kind(), io::ErrorKind::NotADirectory);
    let named = format!("{}: ", below.display());
    assert!(error.to_string().starts_with(&named), "{error}");
}

#[test]
fn a_candidate_whose_directory_fails_for_another_cause_than_a_refusal_is_an_error() {
    let scratch = Scratch::new("rename-noreplace-unmade");
    let elsewhere = std::fs::metadata(&scratch.0).unwrap().dev().wrapping_add(1);
    let failing = |kind: io::ErrorKind| {
        apart_by(&[&scratch.0], elsewhere, |_| {
            Err(io::Error::new(kind, "no directory"))
        })
    };
    let shown = scratch.0.display();
    for kind in [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::ReadOnlyFilesystem,
    ] {
        let (made, passed) = failing(kind).unwrap_or_else(|error| panic!("{kind:?}: {error}"));
        assert!(made.is_none(), "{kind:?}");
        let refusal = format!("{shown} admits no scratch directory: no directory");
        assert_eq!(passed, [refusal], "{kind:?}");
    }
    let Err(error) = failing(io::ErrorKind::StorageFull) else {
        panic!("a full file system is no refused candidate");
    };
    assert_eq!(error.kind(), io::ErrorKind::StorageFull);
    assert_eq!(error.to_string(), format!("{shown}: no directory"));
}

#[test]
fn a_candidate_on_another_device_that_admits_no_directory_is_passed_over_with_its_refusal() {
    let scratch = Scratch::new("rename-noreplace-refusing");
    let (shared, private) = (scratch.0.join("shared"), scratch.0.join("private"));
    for made in [&shared, &private] {
        crate::paths::tests::private_dir(made).unwrap();
    }
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o777)).unwrap();
    let own = std::fs::metadata(&scratch.0).unwrap().dev();
    let elsewhere = own.wrapping_add(1);
    let refusal = format!("{} admits no scratch directory: ", shared.display());
    let (made, passed) = apart(&[&shared, &private], elsewhere).unwrap();
    let made = made.expect("the second candidate admits a scratch directory");
    assert_eq!(made.0.parent(), Some(private.as_path()));
    assert!(made.0.is_dir());
    assert_eq!(passed.len(), 1, "{passed:?}");
    assert!(passed[0].starts_with(&refusal), "{passed:?}");
    let (made, passed) = apart(&[&shared], elsewhere).unwrap();
    assert!(made.is_none());
    assert_eq!(passed.len(), 1, "{passed:?}");
    assert!(passed[0].starts_with(&refusal), "{passed:?}");
    assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 0);
    let (made, passed) = apart(&[&private], own).unwrap();
    assert!(made.is_none());
    let same = format!(
        "{} lies on the scratch directory's file system",
        private.display()
    );
    assert_eq!(passed, [same]);
}

#[test]
fn the_rename_is_one_system_call_by_number_with_six_words_behind_it() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tools/rename_noreplace/mod.rs");
    let text = std::fs::read_to_string(&source).expect("the module's source reads");
    let wrapper = ["libc::", "renameat2("].concat();
    assert_eq!(text.matches(&wrapper).count(), 0, "{wrapper}");
    let call = "libc::syscall(\n            libc::SYS_renameat2,\n            cwd,\n            \
                source.as_ptr() as Word,\n            cwd,\n            target.as_ptr() as Word,\n            \
                flags,\n            unused,\n        )";
    assert_eq!(text.matches(call).count(), 1, "the call's seven operands");
    assert!(text.contains("let (cwd, flags, unused): (Word, Word, Word) = ("));
    assert!(text.contains("type Word = libc::c_long;"));
}

#[test]
fn a_relative_name_is_renamed_from_the_working_directory() {
    let scratch = Scratch::new("rename-noreplace-relative");
    std::fs::write(scratch.0.join("staged"), "staged").unwrap();
    let moved = std::thread::scope(|scope| {
        let moving = scope.spawn(|| {
            // SAFETY: `unshare` takes `CLONE_FS` by value; on success the calling thread holds
            // its own working directory.
            assert_eq!(unsafe { libc::unshare(libc::CLONE_FS) }, 0);
            std::env::set_current_dir(&scratch.0).expect("the thread enters the directory");
            renamed(Path::new("staged"), Path::new("copy"))
        });
        moving.join().expect("the rename returns")
    });
    assert_eq!(moved, 0);
    assert_eq!(
        std::fs::read_to_string(scratch.0.join("copy")).unwrap(),
        "staged"
    );
    assert!(!scratch.0.join("staged").exists());
}
