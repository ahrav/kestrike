//! [`QuintDeclaration`] reads its file at the first call and at no later one: each case changes
//! what stands at the declaration's path behind the first call and asks again.

use std::fs;

use super::{QUINT, QuintDeclaration};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;

/// A second call takes the first call's parse, whatever the file holds by then, and a
/// declaration that was absent at the first call stays absent once a file stands at its path.
/// A reader that opened the path at each call would return the second text, and one that kept
/// a parse but no failure would find the file that the absent declaration's checkout gained.
#[test]
fn a_second_call_takes_the_first_read_s_parse_or_its_failure() {
    let scratch = Scratch::new("verify-receipts-quint-declaration");
    let file = scratch.0.join(QUINT);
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
