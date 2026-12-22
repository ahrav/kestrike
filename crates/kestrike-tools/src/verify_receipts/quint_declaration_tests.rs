//! [`QuintDeclaration`] reads its file at the first call and at no later one, tells a
//! declaration that is absent from one that stands and cannot be opened, and writes a repeated
//! member's name so that it adds no line end to the crash and reads as no other name. The
//! first case changes what stands at the declaration's path behind the first call and asks
//! again; the second plants a file whose open fails; the third repeats members whose names
//! hold line ends, a backslash and characters that stand as they are.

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

/// The crash of a repeated member writes the member's name so that the name adds no line end
/// to the crash and two names never read alike. Each row is a name as the file spells it and
/// as the crash writes it. A line feed, a carriage return, an escape character, a delete, a
/// next line, a line separator, a paragraph separator and a right-to-left override are each an
/// escape: a writer that escaped the line feed alone, the ASCII controls alone or the control
/// characters alone would leave one of them as it is, and a reader of the crash that ends a
/// line there would read text of the file's own choosing as a line of standard error. A
/// backslash is doubled, so the name that holds a backslash and `n` is not written as the name
/// that holds a line feed is. A letter outside ASCII and a double quote stand as they are,
/// where a writer that escaped every character outside the plain ones would rewrite them. Each
/// row holds the whole fault, with the declaration's path as the fixture spells it.
#[test]
fn the_crash_of_a_repeated_member_writes_its_name_on_one_line_and_as_no_other_name() {
    let scratch = Scratch::new("verify-receipts-quint-declaration");
    let file = scratch.0.join(QUINT_DECLARATION);
    fs::create_dir_all(file.parent().expect("a directory")).expect("the directory is made");
    let names = [
        (r"a\nb", r"a\nb"),
        (r"a\\nb", r"a\\nb"),
        (r"a\rb", r"a\rb"),
        (r"a\u001bb", r"a\x1bb"),
        (r"a\u007fb", r"a\x7fb"),
        (r"a\u0085b", r"a\x85b"),
        (r"a\u2028b", r"a\u2028b"),
        (r"a\u2029b", r"a\u2029b"),
        (r"a\u202eb", r"a\u202eb"),
        ("\u{e9}\\\"", "\u{e9}\""),
    ];
    for (spelled, written) in names {
        let repeating = format!(r#"{{"tests": [], "{spelled}": 1, "{spelled}": 2}}"#);
        fs::write(&file, repeating).expect("the declaration is written");
        let read = QuintDeclaration::new(&scratch.0);
        let fault = read.value().expect_err("a repeated member gives no value");
        let crash = format!(
            "Crash: unreadable {}: repeated member {written}",
            file.display()
        );
        assert_eq!(fault.to_string(), crash, "{spelled}");
    }
}
