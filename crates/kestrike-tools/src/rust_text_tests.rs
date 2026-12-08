use std::path::Path;

use crate::classes::{is_digit, is_word};
use crate::install_digest::tests::{Recorded, refused_a_read, rows};
use crate::rust_text::{
    FUNCTION, IGNORE, Lexeme, UnclosedComment, Unreadable, blank, code, code_text, lexemes,
    masked_literals, source_decoded, source_text, utf8_decoded, utf8_text,
};
use crate::text::Text;

use Lexeme::{Char, Comment, String, Unclosed};

type Spans = &'static [(Lexeme, usize, usize)];

/// Each case gives a Rust source and the spans `lexemes` yields for it, as byte offsets.
#[rustfmt::skip]
const CASES: &[(&str, Spans)] = &[
    ("/* never closed\n", &[(Unclosed, 0, 16)]),
    ("// A stale model.\n", &[(Comment, 0, 17)]),
    ("// The live model.\n", &[(Comment, 0, 18)]),
    ("\n    include!(\"unseen.rs\");\n", &[(String, 14, 25)]),
    ("#[cfg(not(refusal = \"keeps\"))]", &[(String, 20, 27)]),
    ("\naxiom /* reason */ fn hole();\n", &[(Comment, 7, 19)]),
    ("#[test]\nfn probe() { \"kept\"; }\n", &[(String, 21, 27)]),
    ("/* kani::proof\nfn harness() {}\n", &[(Unclosed, 0, 31)]),
    ("#[path = \"loop.rs\"]\nmod looped;\n", &[(String, 9, 18)]),
    ("#[path = \"extra.inc\"]\nmod extra;\n", &[(String, 9, 20)]),
    ("#[test]\nfn probe() { \"linted\"; }\n", &[(String, 21, 29)]),
    ("#[test]\nfn probe() { \"shared\"; }\n", &[(String, 21, 29)]),
    ("\n#[test]\nfn probe() { \"second\"; }\n", &[(String, 22, 30)]),
    ("\n#[test]\nfn probe() { \"planted\"; }\n", &[(String, 22, 31)]),
    ("#[path = \"flat/part.rs\"]\nmod part;\n", &[(String, 9, 23)]),
    ("const S: &str = \"kani::any_where\";\n", &[(String, 16, 33)]),
    ("/* const FAMILY: [History; 1] = [];\n", &[(Unclosed, 0, 36)]),
    ("#[path = \"storage/fill.rs\"]\nmod fill;\n", &[(String, 9, 26)]),
    ("// note\u{d} kani::stub();\nfn harness() {}\n", &[(Comment, 0, 22)]),
    ("\n    #[path = \"moved.rs\"]\n    mod inner;\n", &[(String, 14, 24)]),
    ("\n#[verifier:: /* reason */ external_body]\n", &[(Comment, 14, 26)]),
    ("include!(\"cycle.rs\");\n#[test]\nfn turns() {}\n", &[(String, 9, 19)]),
    ("fn harness() { kani /* gap */ ::\n    stub(); }\n", &[(Comment, 20, 29)]),
    ("#[path = \"../../../../../../outside.rs\"]\nmod m0;\n", &[(String, 9, 39)]),
    ("#[path = \"../../../../../undeclared.rs\"]\nmod m0;\n", &[(String, 9, 39)]),
    ("// note\u{d}/* \nfn harness() { kani::stub(); }\n// */\n", &[(Comment, 0, 11), (Comment, 43, 48)]),
    ("#[path = concat!(\"storage/\", \"fill.rs\")] mod fill;\n", &[(String, 17, 27), (String, 29, 38)]),
    ("const FAMILY: [History; 1] = [history(\"h-family\")];\n", &[(String, 38, 48)]),
    ("\n    const OPEN: &str = \"{\";\n#[test]\nfn witness() {}\n", &[(String, 24, 27)]),
    ("m!('r\"x\\\"/* /* */\");\nword.store(1, Ordering::Relaxed);\n", &[(String, 5, 18)]),
    ("word.store(1, Ordering::Relaxed);\n/* open\nword.swap(0);\n", &[(Unclosed, 34, 56)]),
    ("assert_eq!(winners.len(), 1, \"one entrant wins the latch\");", &[(String, 29, 57)]),
    ("// assert_eq!(winners.len(), 1, \"one entrant wins the latch\");", &[(Comment, 0, 62)]),
    ("assert!(durable, \"a slot returned before its block persisted\");", &[(String, 17, 61)]),
    ("\nproof fn hole() ensures false { assume /* reason */ (false); }\n", &[(Comment, 40, 52)]),
    ("include!(\"../../../../../crates/kestrike/src/storage/slot.rs\");\n", &[(String, 9, 61)]),
    ("#[path = \"../../../../../crates/kestrike/src/planted.rs\"]\nmod m0;\n", &[(String, 9, 56)]),
    ("/* a /* b */ word.swap(0); c */ word.store(1, Ordering::Relaxed);\n", &[(Comment, 0, 31)]),
    ("assert_eq!(counts(&storage), (0, 0), \"every registration ended once\");", &[(String, 37, 68)]),
    ("#[path = \"../../../../../crates/kestrike/src/storage/slot.rs\"]\nmod m0;\n", &[(String, 9, 61)]),
    ("#[path = \"../../../../../crates/kestrike/src/storage/extra.rs\"]\nmod m0;\n", &[(String, 9, 62)]),
    ("#[path = r\"../../../../../crates/kestrike/src/storage/slot.rs\"]\nmod m0;\n", &[(String, 9, 62)]),
    ("#[path  =  \"../../../../../crates/kestrike/src/storage/slot.rs\"]\nmod m0;\n", &[(String, 11, 63)]),
    ("#[test]\nfn at_main() {}\nmod control {\n#[test]\nfn probe() { \"second\"; }\n}\n", &[(String, 59, 67)]),
    ("#[path = \"../../../../../crates/kestrike/src/storage/sl\\x6ft.rs\"]\nmod m0;\n", &[(String, 9, 64)]),
    ("const S: &str = stringify!(a·r\"\\\"/*\");\nfn harness() { kani::stub(); }\n// */\n", &[(String, 30, 34), (Comment, 34, 76)]),
    ("const S: &str = stringify!(r#r\"\\\"/*\");\nfn harness() { kani::stub(); }\n// */\n", &[(String, 30, 36), (Comment, 70, 75)]),
    ("let _ = ['\\x41','\"']; let _ = \"/*\";\nword.store(1, Ordering::Relaxed);\n// */\n", &[(Char, 9, 15), (Char, 16, 19), (String, 30, 34), (Comment, 70, 75)]),
    ("#[path = \"../../../../../crates/kestrike/src/storage/undeclared.rs\"]\nmod m0;\n", &[(String, 9, 67)]),
    ("const S: &str = stringify!('r#r\"\\\"/*\");\nfn harness() { kani::stub(); }\n// */\n", &[(String, 31, 37), (Comment, 71, 76)]),
    ("#[path = \"../../../../../crates/kestrike/src/storage/planted/mod.rs\"]\nmod m0;\n", &[(String, 9, 68)]),
    ("assert_eq!( served, 8, \"the loop stops at the first check after the signal\" );", &[(String, 23, 75)]),
    ("\n    mod nested {\n#[test]\nfn probe() { \"planted\"; }\n    }\n#[test]\nfn probe() {}\n", &[(String, 39, 48)]),
    ("#[path = \"../../../../../crates/kestrike/src/storage/helpers/extra.rs\"]\nmod m0;\n", &[(String, 9, 70)]),
    ("let _ = ['\\u{0_41}','\"']; let _ = \"/*\";\nword.store(1, Ordering::Relaxed);\n// */\n", &[(Char, 9, 19), (Char, 20, 23), (String, 34, 38), (Comment, 74, 79)]),
    ("#[macro_use]\n// the prelude\nextern crate kani;\n#[solver(cadical)]\nfn harness() {}\n", &[(Comment, 13, 27)]),
    ("const S: &str = stringify!('x'br\"\\\"/*\");\nfn harness() { kani::assume(false); }\n// */\n", &[(Char, 27, 30), (String, 31, 35), (Comment, 35, 84)]),
    ("use std::include as inc;\ninc!(\"../../../../../crates/kestrike/src/storage/slot.rs\");\n", &[(String, 30, 82)]),
    ("#[kani::proof]\nconst S: &str = stringify!(\"x\"r\"\\\"/*\");\nfn harness() { kani::stub(); }\n// */\n", &[(String, 42, 45), (String, 45, 49), (Comment, 49, 91)]),
    ("assert!( taken == recorded(first) || taken == recorded(second), \"torn binding {taken:x?}\" );", &[(String, 64, 89)]),
    ("// #[kani::stub(a, b)]\n/* use kani::*; */\n#[kani::proof]\nfn harness() { kani::cover!(true); }\n", &[(Comment, 0, 22), (Comment, 23, 41)]),
    ("#[cfg_attr(kernel = \"x\", path = \"../../../../../crates/kestrike/src/storage/slot.rs\")]\nmod m0;\n", &[(String, 20, 23), (String, 32, 84)]),
    ("// kani::assume(false);\n/// `use kani as k;`\n// extern crate kani;\n// #[kanitool::proof]\nfn harness() {}\n", &[(Comment, 0, 23), (Comment, 24, 44), (Comment, 45, 66), (Comment, 67, 88)]),
    ("    check!(pin::<_, Sequential>(&ERA, &PIN).is_ok(), c\"pin refused\");\n    if CLOSED.load(Ordering::SeqCst) {\n", &[(String, 54, 67)]),
    ("#[cfg(a)]\nmod spliced {\n#[test]\nfn probe() { \"planted\"; }\n}\n#[cfg(not(a))]\nmod spliced {\n    include!(\"unseen.rs\");\n}\n", &[(String, 45, 54), (String, 102, 113)]),
    ("#[path = \"probe.rs\"]\n#[cfg(test)]\nmod probe;\nmod live;\nfn peek(state: &AtomicU64) -> u64 { state.load(Ordering::Acquire) }\n", &[(String, 9, 19)]),
    ("struct S(#[cfg(test)] extern \"C\" fn(u8) -> u8, AtomicU64);\nfn peek(state: &AtomicU64) -> u64 { state.load(Ordering::Acquire) }\n", &[(String, 29, 32)]),
    ("const M: [&str; 4] = [\"r\", \"#r\", r\"\\d\", r#\"a\"b\"#];\nconst B: &[u8] = (br\"x\");\n#[kani::proof]\nfn harness() { kani::cover!(true); }\n", &[(String, 22, 25), (String, 27, 31), (String, 33, 38), (String, 40, 48), (String, 70, 74)]),
    ("    let closed = CLOSED.load(Ordering::SeqCst);\n    check!(pin::<_, Sequential>(&ERA, &PIN).is_ok(), c\"pin refused\");\n    if closed {\n", &[(String, 102, 115)]),
    ("#[cfg(test)]\nextern \"C\" fn probe<A, B>() { X.store(1, Ordering::SeqCst); }\nfn peek(state: &AtomicU64) -> u64 { state.load(Ordering::Acquire) }\n", &[(String, 20, 23)]),
    ("/*\n#[path = \"../../../../../crates/kestrike/src/storage/credit.rs\"]\n*/\n#[path = r\"../../../../../crates/kestrike/src/storage/slot.rs\"]\nmod m0;\n", &[(Comment, 0, 70), (String, 80, 133)]),
    ("assert_eq!(\n    (word.lineage(), (word.0.load(Ordering::SeqCst) >> 8) & 15),\n    (1, WITHDRAWN),\n    \"readiness and authority fields remain intact\"\n);", &[(String, 101, 147)]),
    ("#[path = \"../../../../../crates/kestrike/src/storage/credit_model.rs\"]\nmod m0;\n#[path = \"../../../../../crates/kestrike/src/storage/credit.rs\"]\nmod m1;\n", &[(String, 9, 69), (String, 88, 142)]),
    ("assert_eq!(returned.load(std::sync::atomic::Ordering::Acquire), 0); assert!( !supervisor.verified(), \"an unacknowledged request verifies no containment\" );", &[(String, 101, 152)]),
    ("fn store(hold: &Hold<'_>", &[]),
    ("fn install<'s, P: Platform>", &[]),
    ("impl<'w, W: SeqWord> Busy<'w, W>", &[]),
    ("impl Cohort for PassCohort<'_, '_, '_, '_>", &[]),
    ("impl<P: Platform> Drop for FillFollower<'_, P>", &[]),
    ("mod kani {\n    pub fn assert(_: bool, _: &'static str) {}\n}\n", &[]),
];

#[test]
fn each_case_yields_its_spans() {
    for (text, spans) in CASES {
        assert_eq!(lexemes(text), *spans, "{text:?}");
    }
}

#[test]
fn the_view_blanks_each_byte_of_a_span_and_keeps_newlines_and_code() {
    for (text, spans) in CASES {
        let view = code(text);
        assert_eq!(view.len(), text.len(), "{text:?}");
        for (at, (&byte, &seen)) in text.as_bytes().iter().zip(view.as_bytes()).enumerate() {
            let inside = spans
                .iter()
                .any(|&(_, start, end)| (start..end).contains(&at));
            let expected = if inside && byte != b'\n' { b' ' } else { byte };
            assert_eq!(seen, expected, "{text:?} at {at}");
        }
    }
}

#[test]
fn a_blanked_code_point_holds_one_space_for_each_byte() {
    assert_eq!(blank("\u{e9}\n\u{65e5}"), "  \n   ");
}

#[test]
fn raw_strings_lifetimes_and_raw_identifiers_lex_as_the_prefix_rules_state() {
    let cases: &[(&str, Spans)] = &[
        ("m!('r\"x\\\"/* /* */\");", &[(String, 5, 18)]),
        ("let bar\"x\" = 1;", &[(String, 7, 10)]),
        ("br\"x\" cr#\"y\"#", &[(String, 1, 5), (String, 7, 13)]),
        ("abr\"x\"", &[(String, 3, 6)]),
        ("r#type \"s\"", &[(String, 7, 10)]),
        ("r#\"open", &[]),
        ("'a' 'ab 'r#x '1' '1", &[(Char, 0, 3), (Char, 13, 16)]),
        ("'\\u{0_41}' '\\x4' '\\''", &[(Char, 0, 10), (Char, 15, 18)]),
        ("/* a /* b */ c */ d", &[(Comment, 0, 17)]),
        ("x /* a /* b */ c", &[(Unclosed, 2, 16)]),
        ("\"a\\\"b\" \"open", &[(String, 0, 6)]),
        ("//* x\ny", &[(Comment, 0, 5)]),
    ];
    for (text, spans) in cases {
        assert_eq!(lexemes(text), *spans, "{text:?}");
    }
}

#[test]
fn the_ignore_pattern_matches_an_ignore_attribute_and_no_longer_word() {
    let found = |text: &str| {
        IGNORE
            .find_iter(text)
            .map(|m| m.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        found("#[ignore]\n#[ignore = \"slow\"]"),
        ["#[ignore]", "#[ignore = \"slow\"]"]
    );
    assert_eq!(
        found("#[cfg_attr(not(miri), ignore = \"x\")]\n#[cfg_attr(\n    miri,\n    ignore\n)]"),
        [
            "#[cfg_attr(not(miri), ignore = \"x\")]",
            "#[cfg_attr(\n    miri,\n    ignore\n)]"
        ]
    );
    assert!(
        found(concat!(
            "#[ignored]\n#[cfg_attr(miri, ",
            "ignored)]\n#[cfg_attr(miri, should_panic)]"
        ))
        .is_empty()
    );
    assert_eq!(
        found("#[ignore\u{301}]\n#[cfg_attr(x, ignore\u{301})]\n#[cfg_attr(\u{301}ignore)]"),
        [
            "#[ignore\u{301}]",
            "#[cfg_attr(x, ignore\u{301})]",
            "#[cfg_attr(\u{301}ignore)]"
        ]
    );
    assert!(
        found("#[ignore\u{b2}]\n#[cfg_attr(x, ignore\u{b2})]\n#[cfg_attr(\u{b2}ignore)]")
            .is_empty()
    );
    assert_eq!(
        found("#[cfg_attr(x, xignore, ignore)]"),
        ["#[cfg_attr(x, xignore, ignore)]"]
    );
    assert_eq!(
        found("#[cfg_attr(ignore)]\n#[cfg_attr(ignore, x)]\n#[cfg_attr(ignorex)]"),
        ["#[cfg_attr(ignore)]", "#[cfg_attr(ignore, x)]"]
    );
}

#[test]
fn the_function_pattern_takes_the_attributes_and_the_name() {
    let found = |text: &str| {
        FUNCTION
            .find_iter(text)
            .map(|m| m.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        found("#[test]\n#[ignore]\nfn second() {}"),
        ["#[test]\n#[ignore]\nfn second"]
    );
    assert_eq!(
        found("pub(crate) async fn r#type() {}"),
        ["pub(crate) async fn r#type"]
    );
    assert_eq!(found("fn\u{3000}caf\u{e9}()"), ["fn\u{3000}caf\u{e9}"]);
    assert!(found("define() fnord").is_empty());
}

#[test]
fn word_and_digit_classes_are_unicode() {
    assert!(is_word('\u{e9}') && is_word('\u{663}') && is_word('\u{2460}') && is_word('_'));
    assert!(!is_word('\u{200c}') && !is_word('\u{300}') && !is_word('-'));
    assert!(
        is_digit('\u{663}')
            && is_digit('\u{1d7ce}')
            && !is_digit('\u{2460}')
            && !is_digit('\u{b2}')
    );
}

#[test]
fn code_text_blanks_comments_and_refuses_an_unclosed_one_as_the_script_does() {
    let ends = |found: &Result<std::string::String, UnclosedComment>, recorded: &Recorded| match (
        recorded, found,
    ) {
        (Recorded::Text(value), Ok(text)) => text == value,
        (Recorded::Raises { class, words, .. }, Err(refusal)) => {
            class == "Refusal" && refusal.to_string() == *words
        }
        _ => false,
    };
    let rows = rows("code_text");
    for row in &rows {
        let path = row.path("path");
        let found = code_text(row.text("text"), &path);
        assert!(
            ends(&found, &row.expected()),
            "{}: {found:?} against {:?}",
            row.name(),
            row.expected()
        );
        assert_eq!(
            ends(&found, &row.script()),
            row.differs().is_none(),
            "{}",
            row.name()
        );
        if let Err(refusal) = &found {
            assert_eq!(
                refusal.path().as_os_str(),
                path.as_os_str(),
                "{}",
                row.name()
            );
        }
    }
}

/// Where the lexers read a letter assigned after Unicode 13.0 otherwise, the row carries the
/// function's value and the case asserts that it differs from the script's.
#[test]
fn masked_literals_blanks_each_lexeme_behind_its_first_character_as_the_script_does() {
    let rows = rows("masked_literals");
    for row in &rows {
        let found = masked_literals(row.text("text"));
        let (Recorded::Text(expected), Recorded::Text(script)) = (row.expected(), row.script())
        else {
            panic!("{}: the masking returns a text", row.name());
        };
        assert_eq!(found, expected, "{}", row.name());
        assert_eq!(found == script, row.differs().is_none(), "{}", row.name());
    }
}

/// `reads_as_the_script_reads` passes over the rows `needs_permissions` names where `refused_a_read`
/// finds a file of mode 0 open. On each remaining row of `function` it checks `read` against
/// `row.expected()`, and `decode` on
/// the bytes of each row that reads as a text or is refused as outside UTF-8. A refusal names the
/// caller's spelling of the path, where the script names the path `Path` gives; a refusal of bytes
/// outside UTF-8 agrees through `is not UTF-8: ` and the position, and an error of the operating
/// system carries the script's errno.
fn reads_as_the_script_reads(
    function: &str,
    read: fn(&Path) -> Result<std::string::String, Unreadable>,
    decode: fn(&Path, Vec<u8>) -> Result<std::string::String, crate::rust_text::NotUtf8>,
) {
    let rows = rows(function);
    let refused = refused_a_read();
    for row in rows
        .iter()
        .filter(|row| refused || !row.needs_permissions())
    {
        let tree = row.build();
        let spelled = row.path("path");
        let path = if spelled.as_os_str().is_empty() {
            spelled
        } else {
            tree.root().join(spelled)
        };
        let root = Text::from_os(tree.root().as_os_str()).to_string();
        let shown = |words: std::string::String| words.replace(&root, "<root>");
        let found = read(&path);
        if let Err(refusal) = &found {
            assert_eq!(
                refusal.path().as_os_str(),
                path.as_os_str(),
                "{}",
                row.name()
            );
        }
        let displayed = found.as_ref().err().map(ToString::to_string);
        match (row.expected(), found) {
            (Recorded::Text(value), Ok(text)) => {
                assert_eq!(text, value, "{}", row.name());
                let bytes = std::fs::read(&path).expect("the file reads");
                assert_eq!(decode(&path, bytes).ok(), Some(value), "{}", row.name());
            }
            (Recorded::Raises { class, words, .. }, Err(Unreadable::NotUtf8(refusal)))
                if class == "Refusal" =>
            {
                let (head, words) = words
                    .split_once(" is not UTF-8: ")
                    .expect("the script's sentence");
                let found = shown(displayed.expect("a refusal displays"));
                assert!(
                    found.starts_with(&format!("{head} is not UTF-8: ")),
                    "{}: {found}",
                    row.name()
                );
                let position: std::string::String = words
                    .split_once("in position ")
                    .expect("the script names the position")
                    .1
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                assert_eq!(
                    refusal.error().valid_up_to().to_string(),
                    position,
                    "{}",
                    row.name()
                );
                let bytes = std::fs::read(&path).expect("the file reads");
                let decoded = decode(&path, bytes).expect_err("the bytes are refused");
                assert_eq!(
                    decoded.path().as_os_str(),
                    path.as_os_str(),
                    "{}",
                    row.name()
                );
                assert_eq!(
                    decoded.error().valid_up_to().to_string(),
                    position,
                    "{}",
                    row.name()
                );
            }
            (
                Recorded::Raises {
                    class, errno: None, ..
                },
                Err(Unreadable::Io(error)),
            ) if class == "InvalidInput" => {
                assert_eq!(
                    (error.error().kind(), error.error().raw_os_error()),
                    (std::io::ErrorKind::InvalidInput, None),
                    "{}",
                    row.name()
                );
            }
            (
                Recorded::Raises {
                    errno: Some(errno),
                    words,
                    ..
                },
                Err(Unreadable::Io(error)),
            ) => {
                assert_eq!(
                    error.error().raw_os_error(),
                    Some(errno),
                    "{}: {error}",
                    row.name()
                );
                let spelled = Text::from_os(path.as_os_str());
                assert!(
                    displayed.is_some_and(|shown| shown.starts_with(&format!("{spelled}: "))),
                    "{}",
                    row.name()
                );
                let shown_path = shown(spelled.to_string());
                assert!(
                    words.ends_with(&format!(": '{shown_path}'")),
                    "{}: {words}",
                    row.name()
                );
            }
            (script, found) => panic!("{}: {script:?} against {found:?}", row.name()),
        }
    }
}

#[test]
fn utf8_text_reads_a_file_whole_and_refuses_bytes_outside_utf8_as_the_script_does() {
    reads_as_the_script_reads("utf8_text", utf8_text, utf8_decoded);
}

#[test]
fn source_text_reads_each_crlf_as_lf_and_keeps_a_lone_cr_as_the_script_does() {
    reads_as_the_script_reads("source_text", source_text, source_decoded);
}

#[test]
fn an_unclosed_comment_names_a_path_outside_utf8_as_backslashreplace_writes_it() {
    use std::os::unix::ffi::OsStrExt;
    let path = Path::new(std::ffi::OsStr::from_bytes(b"src/./\xff.rs"));
    let refusal = code_text("/* open\n", path).expect_err("the comment never closes");
    assert_eq!(refusal.path().as_os_str(), path.as_os_str());
    assert_eq!(
        refusal.to_string(),
        "src/./\\udcff.rs:1 opens a block comment that never closes"
    );
}

#[test]
fn a_failed_close_behind_a_full_read_ends_the_text_with_the_close_s_error() {
    let scratch = crate::paths::tests::Scratch::new("rust-text");
    let file = scratch.0.join("a.rs");
    std::fs::write(&file, "fn a() {}\n").expect("the file is written");
    let failing = |opened: std::fs::File| {
        crate::fixtures::close(opened).and(Err(std::io::Error::from_raw_os_error(libc::EIO)))
    };
    match crate::rust_text::utf8_closed(&file, failing) {
        Err(Unreadable::Io(error)) => assert_eq!(
            (error.path(), error.error().raw_os_error()),
            (file.as_path(), Some(libc::EIO))
        ),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        crate::rust_text::utf8_closed(&file, crate::fixtures::close).expect("the file reads"),
        "fn a() {}\n"
    );
    let directory = scratch.0.clone();
    for (closer, errno) in [
        (
            failing as fn(std::fs::File) -> std::io::Result<()>,
            libc::EIO,
        ),
        (crate::fixtures::close, libc::EISDIR),
    ] {
        match crate::rust_text::utf8_closed(&directory, closer) {
            Err(Unreadable::Io(error)) => assert_eq!(error.error().raw_os_error(), Some(errno)),
            other => panic!("{other:?}"),
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_packet_of_a_pipe_in_packet_mode_reads_whole() {
    use std::io::Write;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let text = "0123456789".repeat(5);
    let packet = || {
        let mut ends = [0; 2];
        // SAFETY: `pipe2` writes two descriptors into `ends`, an array of two `c_int` that outlives the call.
        let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_DIRECT | libc::O_CLOEXEC) };
        assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
        // SAFETY: `pipe2` returned 0, so each of `ends` is an open descriptor that nothing else owns.
        let (reader, writer) =
            unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
        std::fs::File::from(writer)
            .write_all(text.as_bytes())
            .expect("the packet is written");
        reader
    };
    for read in [utf8_text, source_text] {
        let reader = packet();
        let path = std::path::PathBuf::from(format!("/proc/self/fd/{}", reader.as_raw_fd()));
        assert_eq!(read(&path).expect("the pipe reads"), text);
        drop(reader);
    }
}

fn spaced(text: &str, spans: &[(Lexeme, usize, usize)], skip: usize) -> std::string::String {
    text.char_indices()
        .map(|(at, c)| {
            let inside = spans
                .iter()
                .any(|&(_, start, end)| start + skip <= at && at < end);
            if inside && c != '\n' { ' ' } else { c }
        })
        .collect()
}

#[test]
fn generated_texts_blank_inside_their_lexemes_alone() {
    const PARTS: [char; 16] = [
        '/',
        '*',
        '"',
        '\'',
        'r',
        '#',
        'b',
        'c',
        '\n',
        '\r',
        '\\',
        ' ',
        'x',
        '\u{e9}',
        '\u{870}',
        '\u{1f600}',
    ];
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = |bound: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(state >> 33).expect("31 bits fit") % bound
    };
    for _ in 0..4000 {
        let length = next(40);
        let text: std::string::String = (0..length).map(|_| PARTS[next(PARTS.len())]).collect();
        let spans = lexemes(&text);
        assert_eq!(masked_literals(&text), spaced(&text, &spans, 1), "{text:?}");
        let comments: Vec<_> = spans
            .iter()
            .copied()
            .filter(|&(kind, _, _)| kind == Comment)
            .collect();
        match code_text(&text, Path::new("g.rs")) {
            Ok(view) => {
                assert!(
                    spans.iter().all(|&(kind, _, _)| kind != Unclosed),
                    "{text:?}"
                );
                assert_eq!(view, spaced(&text, &comments, 0), "{text:?}");
            }
            Err(refusal) => {
                let opened = spans
                    .iter()
                    .find(|&&(kind, _, _)| kind == Unclosed)
                    .map(|&(_, start, _)| text[..start].matches('\n').count() + 1);
                assert_eq!(Some(refusal.line()), opened, "{text:?}");
            }
        }
    }
}
