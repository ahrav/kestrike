//! A row over a `.rs` document reads the file's code, with each comment blanked. A row whose
//! region opens with the cut `written` reads the file as it stands.

use kestrike_tools::json::{self, Value};
use kestrike_tools::text::Text;

use super::controls::{NONE, Tree, VEILED, VEILED_WHOLE, failed_on, row_on, within, without};
use super::read::read_text;
use super::source::{FRONTMATTER, LIFETIME, PREFIXED, RESERVED};
use super::texts::joined;
use super::{cut, document, written};

const GUARD: &str = "if !unsettled.retires {";
const ARM: &str = "Err(unsettled) => { if !unsettled.retires { self.owed.remove(&shard); } \
                   Err(self.failed(unsettled.error)) }";
const REMOVAL: &str = "self.owed.remove(&shard);";
const REGION: &str =
    r#"[{"after": "fn retire_lost("}, {"before": "pub(super) fn admits("}, {"flat": true}]"#;

const HEAD: &str = "impl Replacer {
    fn retire_lost(&mut self, shard: Shard, owing: Owing) -> Result<Retired, Failed> {
";
const GUARDED: &str = "        self.owed.insert(shard, owing);
        match self.reconciler.retire_judged(judged) {
            Ok(retired) => Ok(retired),
            Err(unsettled) => {
                if !unsettled.retires {
                    self.owed.remove(&shard);
                }
                Err(self.failed(unsettled.error))
            }
        }
";
const UNGUARDED: &str = "        self.owed.insert(shard, owing);
        match self.reconciler.retire_judged(judged) {
            Ok(retired) => Ok(retired),
            Err(unsettled) => Err(self.failed(unsettled.error)),
        }
";
const TAIL: &str = "    }

    pub(super) fn admits(&self) -> bool {
        true
    }
}
";

/// The row counts the guarded arm and the removal once each in `retire_lost` and holds the
/// insert, the retirement and the arm in order. It passes on the function as written. With the
/// guarded body inside a block comment above a body without the guard, the row reports both
/// counts as 0 and the arm as absent.
#[test]
fn a_code_row_fails_on_a_guard_that_stands_in_a_block_comment_of_its_function() {
    let keys = format!(
        r#", "count": {{"{ARM}": 1, "{REMOVAL}": 1}}, "order": ["self.owed.insert(shard, owing);", "match self.reconciler.retire_judged(judged) {{", "{ARM}"]"#
    );
    let tree = Tree::new();
    let written = format!("{HEAD}{GUARDED}{TAIL}");
    let moved = format!("{HEAD}        /*\n{GUARDED}        */\n{UNGUARDED}{TAIL}");
    tree.write("written.rs", written.as_bytes());
    tree.write("commented.rs", moved.as_bytes());
    assert_eq!(tree.row(&row_on("written.rs", REGION, &keys)), NONE);
    failed_on(
        "commented.rs",
        tree.row(&row_on("commented.rs", REGION, &keys)),
        &[
            &format!("key count {ARM:?}: stands 0 times, and 1 are asked"),
            &format!("key count {REMOVAL:?}: stands 0 times, and 1 are asked"),
            &format!("key order {ARM:?}: absent from the region"),
        ],
    );
    let region = REGION.replacen('[', r#"[{"written": true}, "#, 1);
    assert_eq!(tree.row(&row_on("commented.rs", &region, &keys)), NONE);
}

/// Each text holds `GUARD` in a comment alone: a line comment, a trailing one, an outer and an
/// inner doc comment, a block comment, a nested one and a doc block. An `in` row reports the
/// guard as absent and an `out` row passes. The same rows behind the cut `written` read the file
/// as it stands: the `in` row passes and the `out` row reports the guard as present.
#[test]
fn a_mark_in_a_comment_of_any_kind_is_absent_from_the_code_and_present_behind_the_cut_written() {
    let tree = Tree::new();
    for (name, text) in [
        ("line.rs", "fn f() {\n    // if !unsettled.retires {\n}\n"),
        ("trailing.rs", "fn f() {} // if !unsettled.retires {\n"),
        ("outer.rs", "/// if !unsettled.retires {\nfn f() {}\n"),
        ("inner.rs", "//! if !unsettled.retires {\n"),
        ("block.rs", "fn f() { /* if !unsettled.retires { */ }\n"),
        (
            "nested.rs",
            "/* a /* b */ if !unsettled.retires { */ fn f() {}\n",
        ),
        ("doc.rs", "/** if !unsettled.retires { */\nfn f() {}\n"),
        (
            "quoted.rs",
            "fn f() { let a = \"\\\"\"; } // if !unsettled.retires {\n",
        ),
    ] {
        tree.write(name, text.as_bytes());
        failed_on(
            name,
            tree.row(&row_on(name, "[]", &within(GUARD))),
            &[&format!("key in {GUARD:?}: absent from the region")],
        );
        assert_eq!(
            tree.row(&row_on(name, "[]", &without(GUARD))),
            NONE,
            "{name}"
        );
        let whole = r#"[{"written": true}]"#;
        assert_eq!(
            tree.row(&row_on(name, whole, &within(GUARD))),
            NONE,
            "{name}"
        );
        failed_on(
            name,
            tree.row(&row_on(name, whole, &without(GUARD))),
            &[&format!("key out {GUARD:?}: present in the region")],
        );
    }
}

/// Each text holds `GUARD` in code behind a literal that holds a comment opener or a quote: a
/// string, a raw string, a byte string, a character and a lifetime. The opener inside the literal
/// opens no comment, so an `in` row finds the guard.
#[test]
fn a_comment_opener_inside_a_literal_leaves_the_code_behind_it_in_the_reading() {
    let tree = Tree::new();
    for (name, text) in [
        (
            "string.rs",
            "fn f() { let a = \"// a /* b\"; if !unsettled.retires { } }\n",
        ),
        (
            "raw.rs",
            "fn f() { let a = r#\"/* \" \"#; if !unsettled.retires { } }\n",
        ),
        (
            "bytes.rs",
            "fn f() { let a = b\"//\"; if !unsettled.retires { } }\n",
        ),
        (
            "raw-bytes.rs",
            "fn f() { let a = br\"//\\\"; if !unsettled.retires { } }\n",
        ),
        (
            "character.rs",
            "fn f() { let a = ['\"', '/', '\\'']; if !unsettled.retires { } /* \" */ }\n",
        ),
        (
            "lifetime.rs",
            "fn f<'a>(a: &str) { if !unsettled.retires { } } // '\n",
        ),
    ] {
        tree.write(name, text.as_bytes());
        assert_eq!(
            tree.row(&row_on(name, "[]", &within(GUARD))),
            NONE,
            "{name}"
        );
        failed_on(
            name,
            tree.row(&row_on(name, "[]", &without(GUARD))),
            &[&format!("key out {GUARD:?}: present in the region")],
        );
    }
}

/// The reading holds one blank for each character of a comment and keeps each line feed, so a
/// line of the reading is the same line of the file. A document of another suffix keeps its
/// comments.
#[test]
fn the_reading_of_a_rust_file_blanks_each_comment_and_keeps_its_lines() {
    let tree = Tree::new();
    let text = "//! a\nfn f() {} // b\n/* c\nd */ fn g() {}\n/// é\nfn h() {}\n";
    let code = "     \nfn f() {}     \n    \n     fn g() {}\n     \nfn h() {}\n";
    tree.write("a.rs", text.as_bytes());
    tree.write("a.sh", text.as_bytes());
    assert_eq!(tree.document("a.rs").as_deref(), Ok(code));
    assert_eq!(tree.document("a.sh").as_deref(), Ok(text));
    let line = r#"[{"line": "     fn g()"}]"#;
    assert_eq!(
        tree.row(&row_on("a.rs", line, r#", "equals": "     fn g() {}""#)),
        NONE
    );
}

/// A block comment that never closes refuses its document with the comment's line, and a row of
/// the document fails with the refusal. A row behind the cut `written` reads the file. A string
/// that never closes refuses its document with the string's line.
#[test]
fn a_rust_file_whose_block_comment_never_closes_is_refused_with_the_comment_s_line() {
    let tree = Tree::new();
    tree.write("quote.rs", b"fn f() {}\nfn g() { let a = \"b; }\n");
    assert_eq!(
        tree.document("quote.rs"),
        Err("line 2 opens a literal that never closes".to_owned())
    );
    let refusal = "line 2 opens a block comment that never closes";
    tree.write("open.rs", b"fn f() {}\n/* a\nfn g() {}\n");
    assert_eq!(tree.document("open.rs"), Err(refusal.to_owned()));
    for keys in [within("fn f()"), without("fn g()")] {
        failed_on(
            "open.rs",
            tree.row(&row_on("open.rs", "[]", &keys)),
            &[refusal],
        );
    }
    let whole = r#"[{"written": true}]"#;
    assert_eq!(tree.row(&row_on("open.rs", whole, &within("fn g()"))), NONE);
}

#[test]
fn a_rust_file_with_a_lifetime_the_compiler_refuses_is_refused_with_the_lifetime_s_line() {
    let tree = Tree::new();
    for (name, text) in [
        (
            "emoji.rs",
            "fn f() {\n    let a = '\u{1f600}; let gate = The_gate_holds;\n}\n",
        ),
        (
            "digit.rs",
            "fn f() {\n    let a = '0a; let gate = The_gate_holds;\n}\n",
        ),
    ] {
        let refusal = format!("line 2 opens {LIFETIME}");
        tree.write(name, text.as_bytes());
        assert_eq!(tree.document(name), Err(refusal.clone()), "{name}");
        let row = tree.row(&row_on(name, "[]", &within("The_gate_holds")));
        failed_on(name, row, &[&refusal]);
    }
    for (name, text) in [
        (
            "emoji-hash.rs",
            "fn f() {\n    let a = '\u{1f600}#; let gate = The_gate_holds;\n}\n",
        ),
        (
            "prefix.rs",
            "fn f() {\n    let a = 'a#; let gate = The_gate_holds;\n}\n",
        ),
    ] {
        let refusal = format!("line 2 opens {PREFIXED}");
        tree.write(name, text.as_bytes());
        assert_eq!(tree.document(name), Err(refusal.clone()), "{name}");
        let row = tree.row(&row_on(name, "[]", &within("The_gate_holds")));
        failed_on(name, row, &[&refusal]);
    }
    for (name, text) in [
        (
            "guarded.rs",
            "fn f() {\n    let a = stringify!(#\"The_gate_holds\"); let gate = The_gate_holds;\n}\n",
        ),
        (
            "hashes.rs",
            "fn f() {\n    let a = stringify!(##\"The_gate_holds\"#); let gate = The_gate_holds;\n}\n",
        ),
    ] {
        let refusal = format!("line 2 opens {RESERVED}");
        tree.write(name, text.as_bytes());
        assert_eq!(tree.document(name), Err(refusal.clone()), "{name}");
        let row = tree.row(&row_on(name, "[]", &within("The_gate_holds")));
        failed_on(name, row, &[&refusal]);
    }
    for (name, text) in [
        (
            "emoji-name.rs",
            "fn f<'\u{2139}>(x: &'\u{2139} u8) -> &'\u{2139} u8 { let gate = The_gate_holds; x }\n",
        ),
        (
            "raw.rs",
            "fn f<'r#a>(x: &'r#a u8) { let gate = The_gate_holds; }\n",
        ),
        (
            "named.rs",
            "fn f<'a>(x: &'a str) { let gate = The_gate_holds; }\n",
        ),
        (
            "closed.rs",
            "fn f() { let a = '\u{1f600}'; let gate = The_gate_holds; }\n",
        ),
        (
            "number.rs",
            "fn f() { let a = '0'; let gate = The_gate_holds; }\n",
        ),
    ] {
        tree.write(name, text.as_bytes());
        let row = tree.row(&row_on(name, "[]", &within("The_gate_holds")));
        assert_eq!(row, NONE, "{name}");
    }
}

#[test]
fn a_rust_file_that_opens_with_a_frontmatter_block_is_refused_with_the_block_s_line() {
    let tree = Tree::new();
    for (name, text, line) in [
        (
            "block.rs",
            "---\nlet gate = The_gate_holds;\n---\nfn main() {}\n",
            1,
        ),
        (
            "marked.rs",
            "\u{feff}---\nThe_gate_holds\n---\nfn main() {}\n",
            1,
        ),
        (
            "shebang.rs",
            "#!/usr/bin/env cargo\n---cargo\nThe_gate_holds = 1\n---\nfn main() {}\n",
            2,
        ),
        (
            "below.rs",
            "\n  \n---\nThe_gate_holds\n---\nfn main() {}\n",
            3,
        ),
        (
            "inset.rs",
            "\n  ---\nThe_gate_holds\n---\nfn main() {}\n",
            2,
        ),
        ("open.rs", "---\nThe_gate_holds\nfn main() {}\n", 1),
    ] {
        let refusal = format!("line {line} opens {FRONTMATTER}");
        tree.write(name, text.as_bytes());
        assert_eq!(tree.document(name), Err(refusal.clone()), "{name}");
        for keys in [within("The_gate_holds"), without("fn main()")] {
            failed_on(name, tree.row(&row_on(name, "[]", &keys)), &[&refusal]);
        }
        let whole = r#"[{"written": true}]"#;
        let read = tree.row(&row_on(name, whole, &within("The_gate_holds")));
        assert_eq!(read, NONE, "{name}");
    }
    tree.write("later.rs", b"fn main() { let a = 1\n---\n2; }\n");
    assert_eq!(tree.row(&row_on("later.rs", "[]", &within("---"))), NONE);
}

/// The table reader refuses the cut `written` behind another cut, in a row over a document of
/// another suffix than `.rs`, in an entries row and with another value than `true`. The exported
/// `cut` refuses it on a text.
#[test]
fn the_cut_written_stands_first_in_the_region_of_a_row_over_a_rust_file() {
    let elsewhere = "the cut written stands elsewhere than first in the region of a row over a \
                     `.rs` document";
    let entries = r#"{"case": "c", "document": "a.rs", "each": ["a"], "ids": [], "in": ["m"], "region": [{"member": ["b"]}, {"written": true}]}"#;
    for (row, reason) in [
        (
            row_on(
                "a.rs",
                r#"[{"flat": true}, {"written": true}]"#,
                &within("m"),
            ),
            elsewhere.to_owned(),
        ),
        (
            row_on("a.md", r#"[{"written": true}]"#, &within("m")),
            elsewhere.to_owned(),
        ),
        (
            row_on("a.rs.md", r#"[{"written": true}]"#, &within("m")),
            elsewhere.to_owned(),
        ),
        (entries.to_owned(), elsewhere.to_owned()),
        (
            row_on("a.rs", r#"[{"written": false}]"#, &within("m")),
            r#"the cut {"written": false} is unknown"#.to_owned(),
        ),
    ] {
        let refused = read_text("tables/t.json", &format!("{{\"rows\": [{row}]}}"))
            .err()
            .expect("the table is refused");
        assert_eq!(refused, [format!("tables/t.json row 0 case c: {reason}")]);
    }
    let cuts = json::parse_unique(r#"[{"written": true}]"#).expect("the cuts parse");
    assert_eq!(
        cut("// a\n", &cuts),
        Err("cut written: the cut opens the region of a row over a `.rs` document".to_owned())
    );
}

#[test]
fn the_cut_written_fails_on_an_empty_file_as_every_cut_that_leaves_an_empty_text() {
    let tree = Tree::new();
    tree.write("empty.rs", b"");
    tree.write("blank.rs", b"\n");
    let whole = r#"[{"written": true}]"#;
    failed_on(
        "empty.rs",
        tree.row(&row_on("empty.rs", whole, &without(GUARD))),
        &["cut written: the cut leaves an empty text"],
    );
    let read = tree.row(&row_on("blank.rs", whole, &without(GUARD)));
    assert_eq!(read, NONE);
}

#[test]
fn a_flat_reading_counts_a_fragment_in_code_and_none_inside_a_literal_s_content() {
    let tree = Tree::new();
    let text = "fn f() {\n    g();\n}\nconst T: &str = \"fn f() { g(); }\";\n";
    tree.write("code.rs", text.as_bytes());
    let fragment = "fn f() { g(); }";
    let document = tree.document("code.rs").expect("the file reads");
    assert_eq!(joined(&document).matches(fragment).count(), 2);
    let flat = tree.flat("code.rs").expect("the file reads");
    assert_eq!(flat.count(fragment), 1);
    assert_eq!(flat.count("const T: &str = \"fn f()"), 1);
}

/// `written` returns this crate's source reader with its module comment, which `document`
/// blanks, and refuses a path of another suffix.
#[test]
fn the_exported_readers_give_a_committed_rust_file_as_code_and_as_it_stands() {
    let path = "crates/kestrike-tools/tests/readiness_words/source.rs";
    let opening = "//! The source reader";
    let whole = written(path).expect("the file reads");
    let code = document(path).expect("the file reads");
    assert!(whole.starts_with(opening));
    assert!(!code.contains(opening));
    assert!(code.contains("pub(super) fn code("));
    assert_eq!(whole.chars().count(), code.chars().count());
    assert_eq!(whole.matches('\n').count(), code.matches('\n').count());
    assert_eq!(
        written("docs/runbooks/failover/README.md"),
        Err("the path names no `.rs` file".to_owned())
    );
}

/// Each text holds `GUARD` inside a literal's content alone: a string, a raw string, a byte
/// string, a format string, a string over lines, a string behind a literal with a suffix, whose
/// `r` opens no raw string, and a string behind a `#`, which opens it no earlier. The first
/// string stands behind a comment that holds a character of several bytes, which the code holds
/// as one blank, so its veil is counted in the code. An
/// `in` row reports that the guard stands inside a literal alone, a `count` row counts 0 places,
/// an `out` row reports the guard as present, and the `in` row behind the cut `written` passes.
#[test]
fn a_mark_inside_a_literal_s_content_alone_holds_no_place_of_a_code_row() {
    let tree = Tree::new();
    for (name, text) in [
        (
            "string.rs",
            "// é\nfn f() { let a = \"if !unsettled.retires {\"; }\n",
        ),
        (
            "raw.rs",
            "fn f() { let a = r#\"if !unsettled.retires {\"#; }\n",
        ),
        (
            "bytes.rs",
            "fn f() { let a = b\"if !unsettled.retires {\"; }\n",
        ),
        (
            "format.rs",
            "fn f() { panic!(\"é if !unsettled.retires { b\"); }\n",
        ),
        (
            "lines.rs",
            "const A: &str = \"a\nif !unsettled.retires {\nb\";\n",
        ),
        (
            "suffixed.rs",
            "fn f() { let a = stringify!(\"note\"r\"prefix \\\" if !unsettled.retires {\"); }\n",
        ),
        (
            "hashed.rs",
            "fn f() { let a = stringify!(# \"if !unsettled.retires {\"); }\n",
        ),
        (
            "cstring.rs",
            "fn f() { let a = c\"if !unsettled.retires {\"; }\n",
        ),
        (
            "rawbytes.rs",
            "fn f() { let a = br#\"if !unsettled.retires {\"#; }\n",
        ),
        (
            "rawc.rs",
            "fn f() { let a = cr\"if !unsettled.retires {\"; }\n",
        ),
    ] {
        tree.write(name, text.as_bytes());
        failed_on(
            name,
            tree.row(&row_on(name, "[]", &within(GUARD))),
            &[&format!("key in {GUARD:?}: {VEILED}")],
        );
        failed_on(
            name,
            tree.row(&row_on(
                name,
                "[]",
                &format!(r#", "count": {{"{GUARD}": 1}}"#),
            )),
            &[&format!(
                "key count {GUARD:?}: stands 0 times, and 1 are asked"
            )],
        );
        failed_on(
            name,
            tree.row(&row_on(name, "[]", &without(GUARD))),
            &[&format!("key out {GUARD:?}: present in the region")],
        );
        failed_on(
            name,
            tree.row(&row_on(
                name,
                r#"[{"after": "unsettled"}]"#,
                &within("retires"),
            )),
            &["cut after \"unsettled\": the mark is absent"],
        );
        let whole = r#"[{"written": true}]"#;
        assert_eq!(
            tree.row(&row_on(name, whole, &within(GUARD))),
            NONE,
            "{name}"
        );
    }
    failed_on(
        "lines.rs",
        tree.row(&row_on(
            "lines.rs",
            r#"[{"line": "if !unsettled"}]"#,
            &within(GUARD),
        )),
        &["cut line \"if !unsettled\": no line opens with it"],
    );
}

/// A mark that runs from code into a literal, or from a literal into code, holds: its place holds
/// a character of code. The marks open at the literal's quote, end behind its closing quote, and
/// stand in code behind a literal that holds a character of several bytes. A region cut behind
/// the literal's quote keeps the literal's content veiled.
#[test]
fn a_mark_that_holds_a_character_of_code_beside_a_literal_s_content_holds_its_place() {
    let tree = Tree::new();
    let text = "fn f() { let a = \"é if !unsettled.retires {\"; g(a) }\n";
    tree.write("held.rs", text.as_bytes());
    for mark in [
        "let a = \"é if !unsettled.retires {\";",
        "\"é if",
        "retires {\"; g",
        "; g(a) }",
    ] {
        assert_eq!(
            tree.row(&row_on("held.rs", "[]", &within(mark))),
            NONE,
            "{mark}"
        );
        let counted = format!(
            r#", "count": {{{}: 1}}"#,
            json::line(&Value::String(Text::from(mark)))
        );
        assert_eq!(tree.row(&row_on("held.rs", "[]", &counted)), NONE, "{mark}");
    }
    let behind = r#"[{"after": "let a = \""}, {"before": "; g"}]"#;
    failed_on(
        "held.rs",
        tree.row(&row_on("held.rs", behind, &within(GUARD))),
        &[&format!("key in {GUARD:?}: {VEILED}")],
    );
    failed_on(
        "held.rs",
        tree.row(&row_on("held.rs", behind, r#", "starts": "é if""#)),
        &["key starts \"é if\": the region is \"é if !unsettled.retires {\\\"\""],
    );
    failed_on(
        "held.rs",
        tree.row(&row_on(
            "held.rs",
            behind,
            r#", "equals": "é if !unsettled.retires {\"""#,
        )),
        &[&format!(
            "key equals \"\\u00e9 if !unsettled.retires {{\\\"\": {VEILED_WHOLE}"
        )],
    );
}

/// The compiler reads a line comment through a lone carriage return to the next line feed, so a
/// file that holds one is refused with its line: `GUARD` behind it stands in the comment. A row
/// behind the cut `written` reads the file with the return as a line's end. A file whose lines
/// end in a carriage return and a line feed is read as the same file with line feeds: a row finds
/// `GUARD` in its code and not in its comment.
#[test]
fn a_rust_file_with_a_lone_carriage_return_is_refused_and_crlf_line_ends_are_read() {
    let tree = Tree::new();
    let refusal = "line 2 holds a carriage return with no line feed behind it";
    tree.write(
        "lone.rs",
        b"fn f() {\n    // a\rif !unsettled.retires {\n}\n",
    );
    assert_eq!(tree.document("lone.rs"), Err(refusal.to_owned()));
    for keys in [within(GUARD), without(GUARD)] {
        failed_on(
            "lone.rs",
            tree.row(&row_on("lone.rs", "[]", &keys)),
            &[refusal],
        );
    }
    let line = r#"[{"written": true}, {"line": "if !unsettled"}]"#;
    assert_eq!(tree.row(&row_on("lone.rs", line, &within(GUARD))), NONE);
    tree.write(
        "crlf.rs",
        b"fn f() {\r\n    if !unsettled.retires { }\r\n}\r\n// if !settled {\r\n",
    );
    let code = format!(
        "fn f() {{\n    if !unsettled.retires {{ }}\n}}\n{}\n",
        " ".repeat("// if !settled {".len())
    );
    assert_eq!(tree.document("crlf.rs"), Ok(code));
    assert_eq!(tree.row(&row_on("crlf.rs", "[]", &within(GUARD))), NONE);
    failed_on(
        "crlf.rs",
        tree.row(&row_on("crlf.rs", "[]", &within("if !settled {"))),
        &["key in \"if !settled {\": absent from the region"],
    );
}

/// The compiler drops a leading byte order mark and a shebang line, so the reading blanks them
/// and keeps the line feed: a mark on the shebang line alone is absent from the code, a comment
/// opener or a quote on that line opens nothing, and a block comment that never closes below it
/// keeps its line. A row behind the cut `written` finds the shebang's words. A line that opens
/// with `#!` ahead of `[`, with white space or a comment between, is an inner attribute and code.
#[test]
fn a_shebang_line_and_a_leading_byte_order_mark_are_no_code() {
    let tree = Tree::new();
    let body = "fn f() { let a = \"x\"; if !unsettled.retires { } let b = \"y\"; }\n";
    for (name, shebang) in [
        (
            "script.rs",
            "#!/usr/bin/env run /* the-gate-holds".to_owned(),
        ),
        ("quote.rs", "#!/bin/sh \" the-gate-holds".to_owned()),
        ("marked.rs", "\u{feff}#!/bin/sh the-gate-holds".to_owned()),
        ("bom.rs", "\u{feff}// the-gate-holds".to_owned()),
    ] {
        tree.write(name, format!("{shebang}\n{body}").as_bytes());
        let blanks = " ".repeat(shebang.chars().count());
        assert_eq!(
            tree.document(name),
            Ok(format!("{blanks}\n{body}")),
            "{name}"
        );
        assert_eq!(
            tree.row(&row_on(name, "[]", &within(GUARD))),
            NONE,
            "{name}"
        );
        failed_on(
            name,
            tree.row(&row_on(name, "[]", &within("the-gate-holds"))),
            &["key in \"the-gate-holds\": absent from the region"],
        );
        let whole = r#"[{"written": true}]"#;
        assert_eq!(
            tree.row(&row_on(name, whole, &within("the-gate-holds"))),
            NONE,
            "{name}"
        );
    }
    tree.write("open.rs", b"#!/bin/sh\nfn f() {}\n/* a\n");
    assert_eq!(
        tree.document("open.rs"),
        Err("line 3 opens a block comment that never closes".to_owned())
    );
    for (name, text) in [
        ("attribute.rs", "#![allow(the_gate_holds)]\nfn f() {}\n"),
        (
            "spaced.rs",
            "#! /* a */ [allow(the_gate_holds)]\nfn f() {}\n",
        ),
    ] {
        tree.write(name, text.as_bytes());
        assert_eq!(
            tree.row(&row_on(name, "[]", &within("the_gate_holds"))),
            NONE,
            "{name}"
        );
    }
}

/// A step, a field and a section end at the next line that opens with their lead in code. A line
/// with that lead inside a string over lines ends no region: the region runs through the string,
/// so an `out` row finds the code behind it, and the code behind the next such line of code stays
/// outside the region.
#[test]
fn a_step_a_field_and_a_section_run_through_a_lead_inside_a_literal_to_the_next_in_code() {
    let tree = Tree::new();
    for (name, text, region) in [
        (
            "section.rs",
            "## Rules\nconst HIDDEN: &str = \"\n## Inside\n\";\nfn after() {}\n## Later\nfn beyond() {}\n",
            r###"[{"section": "## Rules"}]"###,
        ),
        (
            "step.rs",
            "### Step 1: A\nconst HIDDEN: &str = \"\n# inside\n\";\nfn after() {}\n### Later\nfn beyond() {}\n",
            r#"[{"step": "1"}]"#,
        ),
        (
            "field.rs",
            "### Step 1: A\n- **Action:** const HIDDEN: &str = \"\n- **Inside:** x\n\";\nfn after() {}\n- **Next:** fn beyond() {}\n",
            r#"[{"step": "1", "field": "Action"}]"#,
        ),
    ] {
        tree.write(name, text.as_bytes());
        assert_eq!(
            tree.row(&row_on(name, region, &within("fn after()"))),
            NONE,
            "{name}"
        );
        failed_on(
            name,
            tree.row(&row_on(name, region, &without("fn after()"))),
            &["key out \"fn after()\": present in the region"],
        );
        assert_eq!(
            tree.row(&row_on(name, region, &without("fn beyond()"))),
            NONE,
            "{name}"
        );
    }
}

/// A `member` cut refuses a region that holds a literal's content: a string cut out of its file
/// by text cuts and decoded as JSON would give its words with no mask. The same cuts behind the
/// cut `written` read the file as it stands and decode the string.
#[test]
fn a_member_cut_refuses_a_region_that_holds_a_literal_s_content() {
    let tree = Tree::new();
    tree.write(
        "record.rs",
        b"const A: &str = r#\"\"if !unsettled.retires {\"\"#;\n",
    );
    let cuts = r##"{"after": "r#\""}, {"before": "\"#;"}, {"member": []}"##;
    failed_on(
        "record.rs",
        tree.row(&row_on("record.rs", &format!("[{cuts}]"), &within(GUARD))),
        &[
            "cut member []: the region holds a literal's content, a link's destination or a \
             fence's info string, which a member cut reads as no JSON",
        ],
    );
    let whole = format!(r#"[{{"written": true}}, {cuts}]"#);
    assert_eq!(tree.row(&row_on("record.rs", &whole, &within(GUARD))), NONE);
}

#[test]
fn a_cells_cut_takes_no_decision_row_from_inside_a_literal_s_content() {
    let tree = Tree::new();
    let text = "const TABLE: &str = \"\n| `one` | a | b | c | d\"; const The_gate_holds: u8 = 1;\n";
    tree.write("table.rs", text.as_bytes());
    let cell = r#"[{"cells": "one", "cell": 4}]"#;
    failed_on(
        "table.rs",
        tree.row(&row_on("table.rs", cell, &within("The_gate_holds"))),
        &["cut cells \"one\" cell 4: 0 decision rows lead with it"],
    );
    let written = r#"[{"written": true}, {"cells": "one", "cell": 4}]"#;
    let read = tree.row(&row_on("table.rs", written, &within("The_gate_holds")));
    assert_eq!(read, NONE);
    tree.write("code.rs", b"| `one` | a | b | c | \"d\" The_gate_holds\n");
    let read = tree.row(&row_on("code.rs", cell, &within("The_gate_holds")));
    assert_eq!(read, NONE);
}
