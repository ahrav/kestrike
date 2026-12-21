//! [`QuintDeclaration`] reads its file at the first call and at no later one, and tells a
//! declaration that is absent from one that stands and cannot be opened. The first case changes
//! what stands at the declaration's path behind the first call and asks again; the second
//! plants a file whose open fails.

use std::fs;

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

/// A declaration that stands and cannot be opened is no absent one: a socket at the path fails
/// the open with `ENXIO`, for every user, and both calls return the crash. A reader that took
/// every failed open for an absent file would hold no `blocked` mapping of such a checkout to
/// the lane's validation under an upload that lists the directory of the shard runs.
#[test]
fn a_file_that_stands_and_cannot_be_opened_is_unreadable_and_not_absent() {
    let scratch = Scratch::new("verify-receipts-quint-declaration");
    let file = scratch.0.join(QUINT_DECLARATION);
    fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
    mknodat(CWD, &file, FileType::Socket, Mode::from_raw_mode(0o600), 0).expect("a socket");
    let unopened = QuintDeclaration::new(&scratch.0);
    for fault in [
        unopened.standing().map(|_| ()),
        unopened.value().map(|_| ()),
    ] {
        let reason = fault.expect_err("a socket gives no value").to_string();
        assert!(reason.starts_with("Crash: unreadable "), "{reason}");
        assert!(reason.contains("[Errno 6] "), "{reason}");
    }
}
