//! For a path that ends in `.md`, `document` checks the text for `<!--`. It reports the 1-based
//! line number of the first `<!--`, including one inside a fenced block, but for a line that
//! holds a figure mark alone, which it reads and hides from each row. `document` normalizes
//! CRLF and CR to LF in accepted Markdown and in files it reads as plain text, including
//! suffixless files.

use super::controls::{NONE, Tree, VEILED, failed_on, row_on, within, without};
use super::read::read_text;
use super::walking::Kind;
use super::{document, held, reading};

fn refusal(line: usize) -> String {
    format!(
        "line {line} holds `<!--`; a Markdown document that the word tables read holds no HTML \
         comment and no comment opener, inside a fenced block or outside one, so the writer takes \
         it out of the document"
    )
}

/// Each tuple contains the case name, input text, first opener's 1-based line number, and mark, in
/// that order. `document` returns the refusal, and an `in` row and an `out` row on the mark both
/// fail with it. The control is the same text with the four characters of each opener removed.
/// `document` normalizes its CRLF and CR to LF; the `in` row passes and the `out` row reports the
/// mark as present.
#[test]
fn a_markdown_document_that_holds_a_comment_opener_is_refused_with_the_opener_s_line() {
    let tree = Tree::new();
    for (name, text, line, mark) in [
        (
            "own",
            "## Notes\n\n<!-- a note -->\nThe gate holds.\n",
            3,
            "The gate holds.",
        ),
        (
            "beside",
            "The gate holds. <!-- a note --> It stays.\n",
            1,
            "It stays.",
        ),
        (
            "span",
            "intro\nWrite `a<!--` to open one.\n",
            2,
            "to open one",
        ),
        (
            "fenced",
            "intro\n\n```text\n<!-- shown as code -->\n```\n",
            4,
            "shown as code",
        ),
        ("block", "intro\n<!--\nhidden\n-->\nlast\n", 2, "hidden"),
        ("twice", "a\n<!-- b -->\n<!-- c -->\nd\n", 2, "d"),
        ("ends", "a\r\nb\rc <!--", 3, "c"),
    ] {
        let (refused, control) = (format!("{name}.md"), format!("{name}-control.md"));
        let plain = text.replace("<!--", "");
        tree.write(&refused, text.as_bytes());
        tree.write(&control, plain.as_bytes());
        assert_eq!(tree.document(&refused), Err(refusal(line)), "{name}");
        for keys in [within(mark), without(mark)] {
            failed_on(
                &refused,
                tree.row(&row_on(&refused, "[]", &keys)),
                &[&refusal(line)],
            );
        }
        let read = plain.replace("\r\n", "\n").replace('\r', "\n");
        assert_eq!(tree.document(&control), Ok(read), "{name}");
        assert_eq!(
            tree.row(&row_on(&control, "[]", &within(mark))),
            NONE,
            "{name}"
        );
        failed_on(
            &control,
            tree.row(&row_on(&control, "[]", &without(mark))),
            &[&format!("key out \"{mark}\": present in the region")],
        );
    }
}

/// The guide on writing frees an input or a bound by one of five marks on a line of its own, and a
/// page shows nothing of it. So a row finds the sentences around each mark and no word of the mark:
/// a row whose sentence is the mark's own words fails. Every other comment refuses its document,
/// also where it stands beside a mark, runs on over a second line or holds other words than the five.
/// So does a mark in a fenced or an indented code block, which the page shows as an example.
/// A reader that passed the line and kept its words in the text would pass that row, and one that
/// knew a mark by its words alone would hide the two examples.
#[test]
fn a_figure_mark_alone_on_its_line_passes_and_no_row_finds_a_word_of_it() {
    let tree = Tree::new();
    for (at, words) in [
        "figures: bound",
        "figures: input",
        "figures: tool-time",
        "figures: fault-outcome",
        "figures: simulated host::plan::tests::a_case",
    ]
    .into_iter()
    .enumerate()
    {
        for (kind, text) in [
            (
                "top",
                format!("It ran.\n\n<!-- {words} -->\nThe gate holds.\n"),
            ),
            (
                "listed",
                format!("- It ran.\n\n  <!-- {words} -->\n  The gate holds.\n"),
            ),
            (
                "table",
                format!("It ran.\n\n<!-- {words} -->\n| The gate holds. |\n| --- |\n"),
            ),
        ] {
            let name = format!("{kind}-{at}.md");
            tree.write(&name, text.as_bytes());
            assert_eq!(tree.document(&name), Ok(text), "{name}");
            for shown in ["It ran.", "The gate holds."] {
                let row = row_on(&name, "[]", &within(shown));
                assert_eq!(tree.row(&row), NONE, "{name}");
            }
            let hidden = tree.row(&row_on(&name, "[]", &within(words)));
            failed_on(&name, hidden, &[&format!("key in {words:?}: {VEILED}")]);
        }
    }
    for (name, line) in [
        ("note", "<!-- a note -->"),
        ("behind", "<!-- figures: input --> It holds."),
        ("ahead", "It holds. <!-- figures: input -->"),
        ("quoted", "> <!-- figures: input -->"),
        ("more", "<!-- figures: input, it holds -->"),
        ("sixth", "<!-- figures: reading -->"),
        ("caseless", "<!-- figures: simulated -->"),
        ("two", "<!-- figures: input --><!-- a note -->"),
        ("broken", "<!-- figures: input\n-->"),
        ("parted", "<!-- figures:\ninput -->"),
        ("indented", "    <!-- figures: input -->"),
        ("tabbed", "\t<!-- figures: input -->"),
        ("first", "    <!-- figures: input -->\n\n<!-- a note -->"),
    ] {
        let name = format!("{name}.md");
        let text = format!("It ran.\n\n{line}\nThe gate holds.\n");
        tree.write(&name, text.as_bytes());
        assert_eq!(tree.document(&name), Err(refusal(3)), "{line}");
    }
    let fenced = "```text\n<!-- figures: input -->\n```\nThe gate holds.\n";
    tree.write("fenced.md", fenced.as_bytes());
    assert_eq!(tree.document("fenced.md"), Err(refusal(2)));
}

/// For a path with a suffix other than `.md`, or with no suffix, `document` preserves comment
/// text after newline normalization, and a row finds a mark inside the comment. The same bytes
/// refuse `doc.md`. A JSON record's member keeps its comment under `record.json`, and the same
/// record refuses under `record.md`.
#[test]
fn a_document_whose_name_does_not_end_in_md_is_read_with_the_openers_it_holds() {
    let tree = Tree::new();
    let text = "// <!-- a note --> kept\n<!--\nhidden\n-->\nlast\n";
    for name in ["doc.sh", "doc.txt", "upper.MD", "doc.md.txt", "md"] {
        tree.write(name, text.as_bytes());
        assert_eq!(tree.document(name).as_deref(), Ok(text), "{name}");
        assert_eq!(
            tree.row(&row_on(name, "[]", &within("hidden"))),
            NONE,
            "{name}"
        );
        assert_eq!(
            reading(name, text.to_owned()).as_deref(),
            Ok(text),
            "{name}"
        );
    }
    tree.write("doc.md", text.as_bytes());
    assert_eq!(tree.document("doc.md"), Err(refusal(1)));
    assert_eq!(reading("doc.md", text.to_owned()), Err(refusal(1)));
    let record = br#"{"note": "a <!-- kept --> b"}"#;
    let note = r#"[{"member": ["note"]}]"#;
    let keys = r#", "equals": "a <!-- kept --> b""#;
    tree.write("record.json", record);
    assert_eq!(tree.row(&row_on("record.json", note, keys)), NONE);
    tree.write("record.md", record);
    failed_on(
        "record.md",
        tree.row(&row_on("record.md", note, keys)),
        &[&refusal(1)],
    );
}

/// Each tuple contains the case name, input text, region, keys and the first opener's 1-based line
/// number. Each text holds a comment beside a Markdown or HTML container: after a list item whose
/// first line opens a fence, in an indented code block, in a code span over lines, behind a run
/// of `#`, between `<textarea>` tags, and after a list item's fence that a run at the line's
/// start closes. Each row fails with the refusal.
#[test]
fn a_comment_refuses_its_document_whatever_container_stands_around_it() {
    let tree = Tree::new();
    for (name, text, region, keys, line) in [
        (
            "listed.md",
            "- ```\n  code\n  ```\n\n<!--\nhidden\n-->\nshown\n",
            "[]",
            within("hidden"),
            5,
        ),
        (
            "indented.md",
            "para\n\n    <!-- shown as code -->\n",
            "[]",
            without("shown as code"),
            3,
        ),
        (
            "running.md",
            "Run `before\nx <!-- shown --> y\nafter` now.\n",
            "[]",
            without("shown"),
            2,
        ),
        (
            "heading.md",
            "intro\n###<!-- note --> Step 7: Drain\nbody\n",
            r#"[{"step": "7"}]"#,
            without("intro"),
            2,
        ),
        (
            "textarea.md",
            "<textarea>\n<!-- shown -->\n</textarea>\n",
            "[]",
            without("shown"),
            2,
        ),
        (
            "closed.md",
            "- item\n  ```\n  code\n```\n<!-- shown as code -->\n",
            "[]",
            without("shown as code"),
            5,
        ),
    ] {
        tree.write(name, text.as_bytes());
        failed_on(
            name,
            tree.row(&row_on(name, region, &keys)),
            &[&refusal(line)],
        );
    }
}

/// `walk` reports the refusal for a row whose document holds an opener, with the table, the row's
/// index, its case and the document. The same table over the text without the opener reports
/// nothing.
#[test]
fn the_walk_fails_a_row_of_a_document_that_holds_a_comment_with_the_row_s_line() {
    let table = format!(
        r#"{{"rows": [{}]}}"#,
        row_on("doc.md", "[]", &within("The gate holds."))
    );
    let text = "The gate holds.\n<!-- a note -->\n";
    let (commented, plain) = (Tree::new(), Tree::new());
    for (tree, text) in [
        (&commented, text.to_owned()),
        (&plain, text.replace("<!--", "")),
    ] {
        tree.write("tables/t.json", table.as_bytes());
        tree.write("documents/doc.md", text.as_bytes());
    }
    failed_on("doc.md", commented.walk(Kind::Words), &[&refusal(2)]);
    assert_eq!(plain.walk(Kind::Words), NONE);
}

const FIXTURE: &str = "crates/kestrike-tools/tests/readiness_words/fixtures/comments.md";

/// The exported `document` refuses the committed fixture, whose fourth line opens a comment
/// block, and the exported `held` fails a row on a sentence outside the block and a row on the
/// sentence inside it with that refusal.
#[test]
fn the_exported_readers_refuse_a_committed_document_that_holds_a_comment() {
    assert!(include_str!("fixtures/comments.md").contains("\n<!--\n"));
    assert_eq!(document(FIXTURE), Err(refusal(4)));
    for mark in ["The shown sentence.", "The sentence of a comment block."] {
        let text = format!(r#"{{"rows": [{}]}}"#, row_on(FIXTURE, "[]", &within(mark)));
        let table = read_text("tables/t.json", &text).expect("the table reads");
        let line = format!(
            "tables/t.json row 0 case c: document {FIXTURE}: {}",
            refusal(4)
        );
        assert_eq!(held(&table.rows()[0]), Err(vec![line]), "{mark}");
    }
}
