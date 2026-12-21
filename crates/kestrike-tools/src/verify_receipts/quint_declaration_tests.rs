//! [`QuintDeclaration`] reads its file at the first call and at no later one, through no link,
//! tells a declaration that is absent from one that stands and cannot be read, and names a
//! repeated member on one line. The first case changes what stands at the declaration's path
//! behind the first call and asks again; the others plant an entry that is no regular file, a
//! link, a file in a directory's place, or nothing, and repeat a member whose name holds a
//! line feed.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use rustix::fs::{CWD, FileType, Mode, mknodat};

use super::{QUINT_DECLARATION, QuintDeclaration};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;

/// A second call takes the first call's parse, whatever the file holds by then, and a
/// declaration that was absent at the first call stays absent once a file stands at its path.
/// A reader that opened the path at each call would return the second text, and one that kept
/// a parse but no failure would find the file that the absent declaration's checkout gained.
#[test]
fn a_second_call_takes_the_first_read_s_parse_or_its_failure() {
    let scratch = Scratch::new("verify-receipts-quint-declaration");
    let file = scratch.0.join(QUINT_DECLARATION);
    fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
    let absent = QuintDeclaration::new(&scratch.0);
    assert_eq!(absent.standing(), Ok(None));
    fs::write(&file, r#"{"tests": ["first"]}"#).expect("the declaration is written");
    assert_eq!(absent.standing(), Ok(None));
    let unread = absent
        .value()
        .expect_err("an absent declaration gives no value");
    let reason = unread.to_string();
    assert!(reason.starts_with("Crash: unreadable "), "{reason}");
    let read = QuintDeclaration::new(&scratch.0);
    let first = json::parse(r#"{"tests": ["first"]}"#).expect("a declaration");
    assert_eq!(read.value(), Ok(&first));
    fs::write(&file, r#"{"tests": ["second"]}"#).expect("the declaration is replaced");
    assert_eq!(read.standing(), Ok(Some(&first)));
    fs::remove_file(&file).expect("the declaration is removed");
    assert_eq!(read.value(), Ok::<&Value, _>(&first));
}

/// An entry at the path that is no regular file is a declaration that stands and cannot be
/// read, and no absent one: for a socket, for a FIFO and for a directory both calls return the
/// crash. The FIFO has no writer, and the read opens it for no data, so it does not wait for
/// one. A reader that took an entry it cannot read for an absent file would hold no `blocked`
/// mapping of such a checkout to the lane's validation under an upload that lists the
/// directory of the shard runs.
#[test]
fn an_entry_that_is_no_regular_file_is_unreadable_and_not_absent() {
    let crash = Err("Crash: unreadable <path>: it is no regular file".to_owned());
    for kind in [FileType::Socket, FileType::Fifo] {
        let node = Scratch::new("verify-receipts-quint-declaration");
        let file = node.0.join(QUINT_DECLARATION);
        fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
        mknodat(CWD, &file, kind, Mode::from_raw_mode(0o600), 0).expect("a node at the path");
        assert_eq!(read(&node.0), crash, "{kind:?}");
    }
    let folder = Scratch::new("verify-receipts-quint-declaration");
    fs::create_dir_all(folder.0.join(QUINT_DECLARATION)).expect("a directory at the path");
    assert_eq!(read(&folder.0), crash);
}

/// `read` is what a new [`QuintDeclaration`] of the checkout at `top` says: whether a
/// declaration stands, or the crash with the declaration's path written `<path>`. A value is
/// returned where a declaration stands and nowhere else.
fn read(top: &Path) -> Result<bool, String> {
    let file = top.join(QUINT_DECLARATION);
    let declaration = QuintDeclaration::new(top);
    let standing = declaration.standing().map(|value| value.is_some());
    assert_eq!(declaration.value().is_ok(), standing == Ok(true));
    standing.map_err(|fault| {
        let path = file.display().to_string();
        fault.to_string().replace(&path, "<path>")
    })
}

/// The read follows no link below the checkout's top. A link at the file, to a readable
/// declaration outside the checkout, to no entry or to itself, and a link at the file's
/// directory to a directory that holds a readable declaration, are each the crash that names
/// the link by its path below the top. A regular file where the directory stands is the crash
/// of the failed open. None of them is an absent declaration, which is a path with no entry
/// at the file or at its directory. A reader that followed a link would return the declaration
/// behind the first link and behind the directory's, and one that asked a status of the path
/// would take the two links that do not resolve and the file in the directory's place for an
/// absent declaration.
#[test]
fn a_link_at_a_component_is_unreadable_and_an_entry_that_is_absent_is_absent() {
    let declared = r#"{"tests": ["first"]}"#;
    let outside = Scratch::new("verify-receipts-quint-declaration-outside");
    fs::write(outside.0.join("expected.json"), declared).expect("a declaration outside");
    let checkout = || {
        let scratch = Scratch::new("verify-receipts-quint-declaration");
        fs::create_dir(scratch.0.join("verification")).expect("the directory is made");
        scratch
    };
    let folder = |scratch: &Scratch| scratch.0.join("verification/quint");
    let unreadable = |reason: &str| Err(format!("Crash: unreadable <path>: {reason}"));
    let leaf = "'verification/quint/expected.json' is a symbolic link";
    let targets = [
        outside.0.join("expected.json"),
        PathBuf::from("nowhere"),
        PathBuf::from("expected.json"),
    ];
    for target in targets {
        let scratch = checkout();
        fs::create_dir(folder(&scratch)).expect("the directory is made");
        symlink(&target, folder(&scratch).join("expected.json")).expect("a link at the file");
        assert_eq!(read(&scratch.0), unreadable(leaf), "{target:?}");
    }
    let scratch = checkout();
    symlink(&outside.0, folder(&scratch)).expect("a link at the directory");
    let linked = unreadable("'verification/quint' is a symbolic link");
    assert_eq!(read(&scratch.0), linked);
    let scratch = checkout();
    fs::write(folder(&scratch), "a file\n").expect("a file at the directory");
    let through = unreadable("[Errno 20] Not a directory: '<path>'");
    assert_eq!(read(&scratch.0), through);
    let scratch = checkout();
    assert_eq!(read(&scratch.0), Ok(false));
    fs::create_dir(folder(&scratch)).expect("the directory is made");
    assert_eq!(read(&scratch.0), Ok(false));
    fs::write(folder(&scratch).join("expected.json"), declared).expect("a declaration");
    assert_eq!(read(&scratch.0), Ok(true));
}

/// The crash of a repeated member is one line, whatever the member's name holds. The name here
/// holds a line feed, which the file spells as an escape and the parser decodes: a crash that
/// wrote the decoded name as it is would end its line there and open a second line of standard
/// error with text of the file's own choosing.
#[test]
fn the_crash_of_a_repeated_member_writes_the_control_characters_of_its_name_as_escapes() {
    let scratch = Scratch::new("verify-receipts-quint-declaration");
    let file = scratch.0.join(QUINT_DECLARATION);
    fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
    let repeating = r#"{"tests": [], "a\nb": 1, "a\nb": 2}"#;
    fs::write(&file, repeating).expect("the declaration is written");
    let read = QuintDeclaration::new(&scratch.0);
    let fault = read.value().expect_err("a repeated member gives no value");
    let reason = fault.to_string();
    let named = format!(r"{QUINT_DECLARATION}: repeated member a\nb");
    assert!(reason.ends_with(&named), "{reason}");
    assert!(!reason.contains(char::is_control), "{reason}");
}
