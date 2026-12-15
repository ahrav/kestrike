//! A row over a `.rs` document reads the file's code, with each comment blanked. A row whose
//! region opens with the cut `written` reads the file as it stands.

use kestrike_tools::json::{self, Value};
use kestrike_tools::text::Text;

use super::controls::{Tree, failed_on, row_on};
use super::read::read_text;
use super::{cut, document, written};

const NONE: [String; 0] = [];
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

fn within(mark: &str) -> String {
    format!(r#", "in": ["{mark}"]"#)
}

fn without(mark: &str) -> String {
    format!(r#", "out": ["{mark}"]"#)
}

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
            "character.rs",
            "fn f() { let a = ['\"', '/', '\\'']; /* \" */ if !unsettled.retires { } }\n",
        ),
        (
            "lifetime.rs",
            "fn f<'a>(a: &'a str) { if !unsettled.retires { } } // '\n",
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
/// the document fails with the refusal. A row behind the cut `written` reads the file.
#[test]
fn a_rust_file_whose_block_comment_never_closes_is_refused_with_the_comment_s_line() {
    let tree = Tree::new();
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
    assert_eq!(whole.len(), code.len());
    assert_eq!(
        written("docs/runbooks/failover/README.md"),
        Err("the path names no `.rs` file".to_owned())
    );
}

const VEILED: &str = "stands in the region only inside a literal's content or a link's destination";

fn keyed(key: &str, mark: &str) -> String {
    format!(
        r#", "{key}": [{}]"#,
        json::line(&Value::String(Text::from(mark)))
    )
}

/// Each text holds `GUARD` inside a literal's content alone: a string, a raw string, a byte
/// string, a format string and a string over lines. An `in` row reports that the guard stands
/// inside a literal alone, a `count` row counts 0 places, an `out` row reports the guard as
/// present, and the `in` row behind the cut `written` passes.
#[test]
fn a_mark_inside_a_literal_s_content_alone_holds_no_place_of_a_code_row() {
    let tree = Tree::new();
    for (name, text) in [
        (
            "string.rs",
            "fn f() { let a = \"if !unsettled.retires {\"; }\n",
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
            tree.row(&row_on("held.rs", "[]", &keyed("in", mark))),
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
    assert_eq!(
        tree.row(&row_on(
            "held.rs",
            behind,
            r#", "equals": "é if !unsettled.retires {\"""#
        )),
        NONE
    );
}
