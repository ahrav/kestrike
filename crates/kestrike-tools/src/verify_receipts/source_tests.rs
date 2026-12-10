//! Each test writes its sources under a scratch directory.

use std::fs;
use std::os::unix::fs::symlink;

use super::source::{bounded_text, crate_source};
use super::world_tests::rule_texts;
use crate::json::Text;
use crate::paths::tests::Scratch;

fn fault<T>(result: Result<T, super::fault::Fault>) -> String {
    match result {
        Ok(_) => panic!("the call returns a fault"),
        Err(fault) => fault.to_string(),
    }
}

#[test]
fn a_source_is_read_under_its_directory_and_its_byte_bound_as_utf8() {
    let scratch = Scratch::new("source");
    let under = scratch.0.join("crate");
    fs::create_dir(&under).unwrap();
    fs::write(under.join("plain.rs"), "fn f() {}\n").unwrap();
    fs::write(under.join("bytes.rs"), b"fn f() {}\xff").unwrap();
    fs::write(scratch.0.join("outside.rs"), "fn g() {}\n").unwrap();
    symlink("plain.rs", under.join("near.rs")).unwrap();
    symlink("../outside.rs", under.join("far.rs")).unwrap();
    let read = |name: &str, limit: u64| bounded_text(&under.join(name), &under, limit);
    let file = under.canonicalize().unwrap().join("plain.rs");
    assert_eq!(
        read("plain.rs", 10).unwrap(),
        ("fn f() {}\n".to_owned(), file.clone())
    );
    assert_eq!(read("near.rs", 10).unwrap().1, file);
    let unreadable = |name: &str, reason: &str| {
        format!(
            "Unreadable: {} cannot be read: {reason}",
            under.join(name).display()
        )
    };
    assert_eq!(
        fault(read("plain.rs", 9)),
        unreadable("plain.rs", "it holds more than 9 bytes")
    );
    assert_eq!(
        fault(read("far.rs", 10)),
        unreadable(
            "far.rs",
            &format!("it resolves outside {}", under.display())
        )
    );
    assert_eq!(
        fault(read("bytes.rs", 10)),
        unreadable("bytes.rs", "invalid utf-8 sequence of 1 bytes from index 9")
    );
    assert!(fault(read("absent.rs", 10)).starts_with(&unreadable("absent.rs", "[Errno 2] ")));
    assert_eq!(
        fault(read(".", 10)),
        format!(
            "Unreadable: {} cannot be read: [Errno 21] Is a directory",
            under.display()
        )
    );
}

#[test]
fn a_source_s_text_is_the_text_its_offsets_index() {
    let scratch = Scratch::new("source-text");
    fs::write(
        scratch.0.join("marked.rs"),
        "\u{feff}const A: &str = \"a\r\nb\";\r\n",
    )
    .unwrap();
    fs::write(scratch.0.join("open.rs"), "fn f() {}\n/* never").unwrap();
    let source = crate_source(&scratch.0.join("marked.rs"), &scratch.0).unwrap();
    assert_eq!(source.text, "const A: &str = \"a\nb\";\n");
    assert_eq!(source.views.strings().collect::<Vec<_>>(), [(16, "a\nb")]);
    let open = scratch.0.canonicalize().unwrap().join("open.rs");
    assert_eq!(
        fault(crate_source(&scratch.0.join("open.rs"), &scratch.0)),
        format!(
            "Unreadable: {}:2 opens a block comment that never closes",
            open.display()
        )
    );
}

#[test]
fn a_rule_text_is_a_literal_of_an_array_that_scoped_names() {
    let scratch = Scratch::new("rules");
    let narrate = scratch
        .0
        .join("crates/kestrike/src/net/world_tests/narrate");
    fs::create_dir_all(&narrate).unwrap();
    let rules = r##"
const SAFETY: &[&str] = &["a read returns the last write", r#"an "acked" write stays"#];
const LIVENESS: &[&str] = &[
    "a write is acknowledged once", // "a comment's words"
];
const RETIRED: &[&str] = &["a retired rule"];
const SAFETY_LEVELS: &[u8] = &[1];
fn scoped_later() -> &'static [&'static str] { RETIRED }
pub(crate) fn scoped(scope: Scope) -> &'static [&'static str] {
    match scope { Scope::Safety => SAFETY, _ => LIVENESS }
}
const NAMES: &[&str] = &["SAFETY", "RETIRED"];
"##;
    fs::write(narrate.join("rules.rs"), rules).unwrap();
    let mut texts: Vec<String> = rule_texts(&scratch.0)
        .unwrap()
        .iter()
        .map(Text::to_string)
        .collect();
    texts.sort();
    assert_eq!(
        texts,
        [
            "a read returns the last write",
            "a write is acknowledged once",
            "an \"acked\" write stays"
        ]
    );
    fs::remove_file(narrate.join("rules.rs")).unwrap();
    assert!(fault(rule_texts(&scratch.0)).starts_with("Unreadable: "));
}
