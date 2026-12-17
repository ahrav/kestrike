use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::judged;
use crate::paths::tests::Scratch;
use crate::tools::pre_push_checks::unsignalled;

/// `answered` returns the reason of a refusal, behind the checks that the `Stop` is the refusal
/// [`judged`] documents: exit 1, the reason behind the tool's name, and nothing printed.
fn answered(tmpdir: &Path) -> Result<String, String> {
    judged(Some(OsString::from(tmpdir))).map_err(|stop| {
        assert_eq!((stop.code, stop.named, stop.stdout.as_str()), (1, true, ""));
        stop.stderr
    })
}

fn made(directory: &Path, mode: u32) {
    fs::create_dir(directory).unwrap();
    fs::set_permissions(directory, fs::Permissions::from_mode(mode)).unwrap();
}

/// The word admits a `TMPDIR` of the user's own that only the user can write, and one with the
/// sticky bit, and prints nothing. It refuses a `TMPDIR` whose group or others can write it
/// without the sticky bit, and a private directory below such a one, with the sentence that names
/// the directory. The scratch root stands in the test process's temporary directory, which
/// [`Scratch::new`] holds to the same rule. Each case holds the guard of the pre-push cases that
/// store a signal in the record the rule reads.
#[test]
fn a_scratch_parent_is_admitted_where_no_other_account_can_rename_an_entry_on_its_path() {
    let _unsignalled = unsignalled();
    let scratch = Scratch::new("native-scratch");
    let root = &scratch.0;
    const OPEN: &str = "is writable by its group or by other users and has no sticky bit";
    for (name, mode, admitted) in [
        ("mode-0700", 0o700, true),
        ("mode-0755", 0o755, true),
        ("mode-1777", 0o1777, true),
        ("mode-1775", 0o1775, true),
        ("mode-0775", 0o775, false),
        ("mode-0777", 0o777, false),
        ("mode-0702", 0o702, false),
    ] {
        let directory = root.join(name);
        made(&directory, mode);
        let shown = directory.display();
        let refusal = format!(
            "the scratch directory {shown} {OPEN}; set TMPDIR to a directory that you own and \
             only you can write"
        );
        let expected = if admitted {
            Ok(String::new())
        } else {
            Err(refusal)
        };
        assert_eq!(answered(&directory), expected, "{name}");
        let below = directory.join("below");
        made(&below, 0o700);
        let refusal = format!(
            "the scratch directory {} is reached through {shown}, which {OPEN}; clear those \
             write bits of {shown} or give it the sticky bit, or set TMPDIR to a private \
             directory that is not reached through it",
            below.display()
        );
        let expected = if admitted {
            Ok(String::new())
        } else {
            Err(refusal)
        };
        assert_eq!(answered(&below), expected, "{name}: a directory below it");
    }
}

/// `mktemp -d` fails under a `TMPDIR` that names no directory, so the word refuses one: an absent
/// name and a file.
#[test]
fn a_scratch_parent_that_names_no_directory_is_refused() {
    let _unsignalled = unsignalled();
    let scratch = Scratch::new("native-scratch-missing");
    let root = &scratch.0;
    let absent = root.join("absent");
    let reason = format!(
        "the scratch directory {0} names no directory: {0} does not exist",
        absent.display()
    );
    assert_eq!(answered(&absent), Err(reason));
    let file = root.join("file");
    fs::write(&file, "").unwrap();
    let reason = format!(
        "the scratch directory {0} names no directory: {0} is no directory",
        file.display()
    );
    assert_eq!(answered(&file), Err(reason));
}

/// `mktemp -d` makes its directory under `/tmp` where `TMPDIR` is unset or empty, so the word
/// judges `/tmp` for both.
#[test]
fn an_unset_or_empty_tmpdir_is_judged_as_tmp() {
    let _unsignalled = unsignalled();
    let tmp = judged(Some(OsString::from("/tmp")));
    assert_eq!(judged(None), tmp);
    assert_eq!(judged(Some(OsString::new())), tmp);
    let elsewhere = judged(Some(OsString::from(
        "/tmp/a name no directory of this host has",
    )));
    assert_ne!(elsewhere, tmp, "the word reads the value it is given");
}
