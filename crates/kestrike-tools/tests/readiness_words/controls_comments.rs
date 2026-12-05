//! Each case writes a Markdown document and checks how the cuts, the keys and the walk handle a
//! comment block, an inline comment and a fenced block.

use kestrike_tools::json;

use super::controls::{Tree, failed, failed_on, row_on, words};
use super::read::read_text;
use super::walking::Kind;
use super::{Region, cut, document, held, source, table_lines, without_comments};

const NONE: [String; 0] = [];

/// Each of the six comment blocks holds one line that a cut reads once `unmarked` removes the
/// block's marker lines.
const BLOCKS: &str = "# RB-x

| Status | VERIFIED |
<!--
| Verification | hidden row |
-->
<!--
Outcome: hidden line
-->

## The proof

Capacity holds.
<!--
hidden section
-->
### Step 7: Abandon
- **Precondition:** the gate holds it
<!--
  hidden field
-->
- **Action:** send
<!--
hidden step
-->
## Next

| `shown` | page | late | report | none |
<!--
| `hidden-row` | page | late | report | hidden cell |
-->
";

fn unmarked(text: &str, blocks: usize) -> String {
    assert_eq!(text.matches("<!--\n").count(), blocks);
    assert_eq!(text.matches("-->\n").count(), blocks);
    text.replace("<!--\n", "").replace("-->\n", "")
}

fn absent(mark: &str) -> String {
    format!("key in {mark:?}: absent from the region")
}

fn quoted(text: &str) -> String {
    json::line(&json::Value::String(text.into()))
}

/// A rendered Markdown document shows no line of a comment block, so a mark inside one satisfies no
/// row through any cut. The second document differs from the first in the blocks' marker lines
/// alone, so each failure on the first comes from a block.
#[test]
fn a_mark_in_a_comment_block_alone_is_absent_from_each_cut_and_present_without_the_block_s_markers()
{
    let rows = [
        (r#"[{"step": "7"}]"#, "hidden step", absent("hidden step")),
        (
            r#"[{"step": "7", "field": "Precondition"}]"#,
            "hidden field",
            absent("hidden field"),
        ),
        (
            r###"[{"section": "## The proof"}]"###,
            "hidden section",
            absent("hidden section"),
        ),
        (
            r#"[{"row": "Verification"}]"#,
            "hidden row",
            "cut row \"Verification\": no line opens with it".to_owned(),
        ),
        (
            r#"[{"line": "Outcome:"}]"#,
            "hidden line",
            "cut line \"Outcome:\": no line opens with it".to_owned(),
        ),
        (
            r#"[{"cells": "hidden-row", "cell": 4}]"#,
            "hidden cell",
            "cut cells \"hidden-row\" cell 4: 0 decision rows lead with it".to_owned(),
        ),
        (
            r###"[{"after": "## Next"}]"###,
            "hidden cell",
            absent("hidden cell"),
        ),
        (
            r#"[{"after": "hidden step"}]"#,
            "## Next",
            "cut after \"hidden step\": the mark is absent".to_owned(),
        ),
        (
            r###"[{"before": "## Next"}]"###,
            "hidden step",
            absent("hidden step"),
        ),
        (
            r#"[{"after_last": "- **"}]"#,
            "hidden step",
            absent("hidden step"),
        ),
        (
            r#"[{"flat": true}]"#,
            "hidden section",
            absent("hidden section"),
        ),
        (
            "[]",
            "Outcome: hidden line\n",
            absent("Outcome: hidden line\n"),
        ),
    ];
    let (commented, plain) = (Tree::new(), Tree::new());
    commented.write("doc.md", BLOCKS.as_bytes());
    plain.write("doc.md", unmarked(BLOCKS, 6).as_bytes());
    for (region, mark, reason) in &rows {
        let row = words(region, &format!(r#", "in": [{}]"#, quoted(mark)));
        failed(commented.row(&row), &[reason]);
        assert_eq!(plain.row(&row), NONE, "{region}");
    }
}

const FENCED: &str = "### Step 3: Detach
- **Action:** run the command:

```sh
aws ec2 detach-volume --volume-id <volume-id> # <!-- kept -->
```

```text
<!--
between marker lines
-->
```

~~~
<!-- inside a tilde fence -->
~~~
";

/// A rendered Markdown document shows a fenced block's lines as written, so a row finds a mark
/// there, comment markers included. Without the fences' marker lines the reader strips those
/// comments, and each mark is absent from the same region.
#[test]
fn a_mark_in_a_fenced_block_is_found_with_the_comment_markers_the_fence_holds() {
    let rows = [
        (
            r#"[{"step": "3"}]"#,
            "aws ec2 detach-volume --volume-id <volume-id> # <!-- kept -->",
        ),
        (r#"[{"step": "3"}]"#, "<!-- between marker lines -->"),
        ("[]", "<!--\nbetween marker lines\n-->\n"),
        ("[]", "<!-- inside a tilde fence -->"),
    ];
    let unfenced: String = FENCED
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("```") && !line.starts_with("~~~"))
        .collect();
    assert_eq!(FENCED.lines().count() - unfenced.lines().count(), 6);
    let (fenced, plain) = (Tree::new(), Tree::new());
    fenced.write("doc.md", FENCED.as_bytes());
    plain.write("doc.md", unfenced.as_bytes());
    for (region, mark) in rows {
        let row = words(region, &format!(r#", "in": [{}]"#, quoted(mark)));
        assert_eq!(fenced.row(&row), NONE, "{mark}");
        failed(plain.row(&row), &[&absent(mark)]);
    }
}

const INLINE: &str = "## Notes

<!-- alone on its line -->
   <!-- indented and alone -->
The gate holds. <!-- a note --> It stays.
Run `detach <volume-id>` <!-- a note --> and wait for <state>.

| `shown` | page | late <!-- hidden cell --> | report | none |
";

/// For an `in` mark found only inside a comment on one line, the reader reports the mark absent
/// with the table, row index, case and document. The reader preserves the text beside a comment,
/// including `<volume-id>` and `<state>`, and a decision row's cell loses the comment it holds. The
/// same bytes under a name that ends in `.txt` retain their comments, and in `shown.md` the marks
/// `alone on its line` and `indented and alone` match after their comment delimiters are removed.
#[test]
fn a_comment_inside_a_line_is_left_out_and_the_rest_of_the_line_is_read() {
    let tree = Tree::new();
    tree.write("doc.md", INLINE.as_bytes());
    tree.write("doc.txt", INLINE.as_bytes());
    let shown = INLINE
        .replace("<!-- alone on its line -->", "alone on its line")
        .replace("<!-- indented and alone -->", "indented and alone");
    tree.write("shown.md", shown.as_bytes());
    let within = |mark: &str| format!(r#", "in": [{}]"#, quoted(mark));
    for mark in ["alone on its line", "indented and alone"] {
        failed(tree.row(&words("[]", &within(mark))), &[&absent(mark)]);
        for twin in ["doc.txt", "shown.md"] {
            assert_eq!(tree.row(&row_on(twin, "[]", &within(mark))), NONE, "{twin}");
        }
    }
    let note = r#", "out": ["a note"]"#;
    assert_eq!(tree.row(&words("[]", note)), NONE);
    failed_on(
        "doc.txt",
        tree.row(&row_on("doc.txt", "[]", note)),
        &["key out \"a note\": present in the region"],
    );
    for (lead, whole) in [
        ("The gate", "The gate holds.  It stays."),
        ("Run", "Run `detach <volume-id>`  and wait for <state>."),
    ] {
        let region = format!(r#"[{{"line": {}}}]"#, quoted(lead));
        let keys = format!(r#", "equals": {}"#, quoted(whole));
        assert_eq!(tree.row(&words(&region, &keys)), NONE, "{lead}");
    }
    let marks = r#", "in": ["<volume-id>", "<state>", "The gate holds.", "It stays."]"#;
    assert_eq!(tree.row(&words("[]", marks)), NONE);
    let cell = r#"[{"cells": "shown", "cell": 2}]"#;
    assert_eq!(tree.row(&words(cell, r#", "equals": "late""#)), NONE);
    failed(
        tree.row(&words(cell, &within("hidden cell"))),
        &[&absent("hidden cell")],
    );
    assert_eq!(
        tree.row(&row_on("doc.txt", cell, &within("hidden cell"))),
        NONE
    );
}

const HEADINGS: &str = "### Step 7: Shown
- **Action:** act
<!--
### Step 9: Hidden
- **Action:** hidden act
## Hidden section
hidden words
### Step 7: Hidden twin
-->
the step's last line
## Shown section
shown words
";

/// A cut whose matching headings all lie inside the block fails with `no line opens with it`, the
/// same reason as an absent heading. Step 7 continues through the block, and the `### Step 7: `
/// inside the block leaves that heading single. Without the block's marker lines, cuts can select
/// step 9 and `## Hidden section`, and two headings match step 7.
#[test]
fn a_heading_in_a_comment_block_opens_no_step_and_no_section() {
    let (commented, plain) = (Tree::new(), Tree::new());
    commented.write("doc.md", HEADINGS.as_bytes());
    plain.write("doc.md", unmarked(HEADINGS, 1).as_bytes());
    let any = r#", "nonempty": true"#;
    for (region, reason) in [
        (r#"[{"step": "9"}]"#, "cut step \"9\""),
        (r#"[{"step": "8"}]"#, "cut step \"8\""),
        (
            r###"[{"section": "## Hidden section"}]"###,
            "cut section \"## Hidden section\"",
        ),
        (
            r###"[{"section": "## Absent section"}]"###,
            "cut section \"## Absent section\"",
        ),
    ] {
        let reason = format!("{reason}: no line opens with it");
        failed(commented.row(&words(region, any)), &[&reason]);
    }
    let equals = |region: &str, whole: &str| words(region, &format!(r#", "equals": "{whole}""#));
    for (region, whole) in [
        (
            r#"[{"step": "7"}]"#,
            "### Step 7: Shown - **Action:** act the step's last line",
        ),
        (
            r###"[{"section": "## Shown section"}]"###,
            "## Shown section shown words",
        ),
    ] {
        assert_eq!(commented.row(&equals(region, whole)), NONE, "{region}");
    }
    for (region, whole) in [
        (
            r#"[{"step": "9"}]"#,
            "### Step 9: Hidden - **Action:** hidden act",
        ),
        (
            r###"[{"section": "## Hidden section"}]"###,
            "## Hidden section hidden words ### Step 7: Hidden twin the step's last line",
        ),
    ] {
        assert_eq!(plain.row(&equals(region, whole)), NONE, "{region}");
    }
    failed(
        plain.row(&words(r#"[{"step": "7"}]"#, any)),
        &["cut step \"7\": 2 lines open with it"],
    );
}

/// The `.md` suffix alone triggers comment removal, ahead of member selection: the record's member
/// keeps its comment under `record.json` and loses it under `record.md`.
#[test]
fn a_document_whose_name_does_not_end_in_md_is_cut_from_its_raw_text() {
    let tree = Tree::new();
    let text = "// <!-- a note --> kept\n<!--\nhidden\n-->\nlast\n";
    let marks = r#", "in": ["<!-- a note --> kept", "<!--\nhidden\n-->\n"]"#;
    for name in ["doc.rs", "upper.MD", "doc.md.txt", "md"] {
        tree.write(name, text.as_bytes());
        assert_eq!(tree.document(name).as_deref(), Ok(text), "{name}");
        assert_eq!(tree.row(&row_on(name, "[]", marks)), NONE, "{name}");
    }
    tree.write("doc.md", text.as_bytes());
    assert_eq!(tree.document("doc.md").as_deref(), Ok("//  kept\nlast\n"));
    let record = br#"{"note": "a <!-- kept --> b"}"#;
    let note = r#"[{"member": ["note"]}]"#;
    for (name, whole) in [("record.json", "a <!-- kept --> b"), ("record.md", "a  b")] {
        tree.write(name, record);
        let keys = format!(r#", "equals": "{whole}""#);
        assert_eq!(tree.row(&row_on(name, note, &keys)), NONE, "{name}");
    }
}

/// If a mark appears only inside a comment block, `walk` reports `absent from the region` for the
/// row. The same table over the document without the blocks' marker lines reports nothing.
#[test]
fn the_walk_fails_a_row_whose_mark_stands_in_a_comment_block_alone_with_the_row_s_line() {
    let table = format!(
        r#"{{"rows": [{}]}}"#,
        words(r#"[{"step": "7"}]"#, r#", "in": ["hidden step"]"#)
    );
    let (commented, plain) = (Tree::new(), Tree::new());
    for (tree, text) in [
        (&commented, BLOCKS.to_owned()),
        (&plain, unmarked(BLOCKS, 6)),
    ] {
        tree.write("tables/t.json", table.as_bytes());
        tree.write("documents/doc.md", text.as_bytes());
    }
    failed(commented.walk(Kind::Words), &[&absent("hidden step")]);
    assert_eq!(plain.walk(Kind::Words), NONE);
}

/// A hand case cuts the text that `document` returns, so its `cut` and `table_lines` read the
/// filtered text: the step 7 cut retains `Precondition` and `Action`, and `table_lines` yields one
/// ID, `shown`.
#[test]
fn a_hand_case_s_read_gives_cut_and_table_lines_the_text_without_the_comment_blocks() {
    let tree = Tree::new();
    tree.write("doc.md", BLOCKS.as_bytes());
    let text = tree.document("doc.md").expect("the document reads");
    assert_eq!(
        text,
        "# RB-x\n\n| Status | VERIFIED |\n\n## The proof\n\nCapacity holds.\n### Step 7: Abandon\n\
         - **Precondition:** the gate holds it\n- **Action:** send\n## Next\n\n\
         | `shown` | page | late | report | none |\n"
    );
    let cuts = json::parse_unique(r#"[{"step": "7"}]"#).expect("the cuts read as JSON");
    assert_eq!(
        cut(&text, &cuts),
        Ok(Region::Text(
            "### Step 7: Abandon - **Precondition:** the gate holds it - **Action:** send"
                .to_owned()
        ))
    );
    let ids: Vec<String> = table_lines(&text).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, ["shown"]);
}

const FIXTURE: &str = "crates/kestrike-tools/tests/readiness_words/fixtures/comments.md";

/// The exported `document` and `held` read a committed document without its comments, and `source`
/// returns the committed bytes. The fixture holds a comment block, a comment inside a line and a
/// comment inside a fenced block, which stays.
#[test]
fn the_exported_readers_give_a_committed_document_s_text_without_its_comments_and_its_source() {
    assert_eq!(
        source(FIXTURE).as_deref(),
        Ok(include_str!("fixtures/comments.md"))
    );
    assert_eq!(
        document(FIXTURE).as_deref(),
        Ok(
            "# A document of the comment controls\n\nThe shown sentence.\n\
             Shown ahead.  Shown after.\n\n```text\n<!-- shown in a fenced block -->\n```\n"
        )
    );
    let row = |mark: &str| {
        let keys = format!(r#", "in": [{}]"#, quoted(mark));
        let text = format!(r#"{{"rows": [{}]}}"#, row_on(FIXTURE, "[]", &keys));
        let table = read_text("tables/t.json", &text).expect("the table reads");
        held(&table.rows()[0])
    };
    for mark in [
        "The shown sentence.",
        "Shown after.",
        "<!-- shown in a fenced block -->",
    ] {
        assert_eq!(row(mark), Ok(()), "{mark}");
    }
    for mark in [
        "The sentence of a comment block.",
        "the sentence of a one-line comment",
    ] {
        let line = format!(
            "tables/t.json row 0 case c: document {FIXTURE}: {}",
            absent(mark)
        );
        assert_eq!(row(mark), Err(vec![line]), "{mark}");
    }
}

/// `without_comments` drops a block's closing line that holds blanks or closed comments after its
/// `-->`, treats a block with no closing line as running to the document's end, and keeps the line
/// feed of each kept line, so a heading ahead of a block that ends the document still ends in a
/// line feed and opens its section. A `-->` on a line outside a block stays as text.
#[test]
fn the_reader_drops_each_line_of_a_comment_block_and_keeps_the_lines_outside_one() {
    for (text, shown) in [
        ("a\n<!--\nb\n-->\nd\n", "a\nd\n"),
        ("a\n<!--\nb\n-->  \nd\n", "a\nd\n"),
        ("a\n<!--\nb\n--> <!-- c -->\nd\n", "a\nd\n"),
        ("a\n<!-- b\nc\n", "a\n"),
        ("## Last\n<!--\nb\n-->", "## Last\n"),
        ("<!--\na\n-->", ""),
        ("a\nb", "a\nb"),
        ("a --> b\n", "a --> b\n"),
    ] {
        assert_eq!(
            without_comments("doc.md", text.to_owned()).as_deref(),
            Ok(shown),
            "{text:?}"
        );
        assert_eq!(
            without_comments("doc.rs", text.to_owned()).as_deref(),
            Ok(text),
            "{text:?}"
        );
    }
    let tree = Tree::new();
    tree.write("closed.md", b"intro\n## Last\n<!--\nb\n-->");
    tree.write("open.md", b"intro\n## Last\n<!-- b\nc\n");
    for name in ["closed.md", "open.md"] {
        let row = row_on(
            name,
            r###"[{"section": "## Last"}]"###,
            r###", "equals": "## Last""###,
        );
        assert_eq!(tree.row(&row), NONE, "{name}");
    }
}

const OPENER: &str = "holds a comment's opener that no comment on that line closes; the reader takes a \
                      comment block that starts its line and a comment inside one line, and a \
                      literal opener stands inside a fenced block";
const SPANNED: &str =
    "holds a comment's opener inside a code span; a literal opener stands inside a fenced block";
const ESCAPED: &str =
    "holds a comment's opener behind a backslash; a literal opener stands inside a fenced block";
const TRAILING: &str = "holds text after a comment that starts its line; the page shows that text as \
                        raw HTML, so it stands on a line of its own";
const FENCE: &str =
    "reads as a fence marker once its comment is removed; the comment stands on a line of its own";
const NESTED: &str = "starts with a fence run that opens no fence the reader takes; the reader \
                      takes a fence whose run starts its line behind at most three spaces";

fn refusal(line: usize, words: &str) -> String {
    format!("line {line} {words}")
}

const SPANNING: &str = "## Notes

The gate holds. <!-- opens after text
a hidden sentence
closes here --> It stays.
";

/// A comment that opens after other text and closes on a later line is hidden text that
/// `readiness::blocked` and `readiness::uncommented` leave in place, so the reader refuses the
/// document and each row of it fails with the line's number, whether its mark stands inside the
/// comment or outside. Where the same comment opens at the start of a line of its own, the mark
/// outside holds and the mark inside is absent. Inside a fenced block the three lines hold their
/// marks as written.
#[test]
fn a_comment_that_opens_after_text_and_closes_on_a_later_line_refuses_its_document() {
    let block = SPANNING
        .replace(
            "holds. <!-- opens after text",
            "holds.\n<!-- opens its line",
        )
        .replace("closes here --> It stays.", "closes here -->\nIt stays.");
    assert_eq!(block.lines().count(), SPANNING.lines().count() + 2);
    let tree = Tree::new();
    tree.write("doc.md", SPANNING.as_bytes());
    tree.write("block.md", block.as_bytes());
    tree.write("fenced.md", format!("```text\n{SPANNING}```\n").as_bytes());
    let within = |mark: &str| format!(r#", "in": ["{mark}"]"#);
    for mark in ["a hidden sentence", "The gate holds."] {
        failed(
            tree.row(&words("[]", &within(mark))),
            &[&refusal(3, OPENER)],
        );
    }
    assert_eq!(tree.document("doc.md"), Err(refusal(3, OPENER)));
    for mark in ["The gate holds.", "It stays."] {
        assert_eq!(tree.row(&row_on("block.md", "[]", &within(mark))), NONE);
    }
    failed_on(
        "block.md",
        tree.row(&row_on("block.md", "[]", &within("a hidden sentence"))),
        &[&absent("a hidden sentence")],
    );
    for mark in [
        "a hidden sentence",
        "The gate holds. <!-- opens after text",
        "closes here --> It stays.",
    ] {
        assert_eq!(tree.row(&row_on("fenced.md", "[]", &within(mark))), NONE);
    }
}

/// Each row holds a text that the reader refuses, the refused line's 1-based number counting
/// dropped lines, the words of its form, a control that differs in the refused form alone, and the
/// text the reader returns for the control. The refused text reads as written under `doc.rs` and
/// inside a fenced block of `doc.md`. A line that starts with `-`, `+`, `*` or digits that form no
/// list marker reads as written with the fence run after them.
#[test]
fn each_refused_form_names_its_line_and_its_words_and_its_control_reads() {
    let same = |text: &'static str| (text, text);
    for (text, line, form, (control, shown)) in [
        (
            "x\nA span `<!--` opens what the next `-->` closes.\n",
            2,
            SPANNED,
            same("x\nA span `<x--` opens what the next `-->` closes.\n"),
        ),
        (
            "A span `<!--` alone.\n",
            1,
            SPANNED,
            same("A span `<x--` alone.\n"),
        ),
        (
            "a \\<!-- b --> c\n",
            1,
            ESCAPED,
            ("a <!-- b --> c\n", "a  c\n"),
        ),
        (
            "a\nb\n    <!--\n    c\n    -->\n",
            3,
            OPENER,
            ("a\nb\n<!--\n    c\n    -->\n", "a\nb\n"),
        ),
        ("<!-->\n", 1, OPENER, ("<!---->\n", "\n")),
        (
            "<a title=\"<!--\">x</a>\n",
            1,
            OPENER,
            same("<a title=\"<x--\">x</a>\n"),
        ),
        (
            "a <!-- b --> c <!-- d\n",
            1,
            OPENER,
            ("a <!-- b --> c <!-- d -->\n", "a  c \n"),
        ),
        (
            "a\n<!--\nb\n-->\nc <!-- d\n",
            5,
            OPENER,
            ("a\n<!--\nb\n-->\nc <!-- d -->\n", "a\nc \n"),
        ),
        (
            "a\n<!--\nb\n--> c <!-- d\ne\n",
            4,
            OPENER,
            ("a\n<!--\nb\n--> <!-- d -->\ne\n", "a\ne\n"),
        ),
        (
            "a\n<!--\nb\n--> DRAFT\n",
            4,
            TRAILING,
            ("a\n<!--\nb\n-->\nDRAFT\n", "a\nDRAFT\n"),
        ),
        ("<!-- a --> b\n", 1, TRAILING, ("<!-- a -->\nb\n", "\nb\n")),
        (
            "~<!-- note -->~~\nrow\n",
            1,
            FENCE,
            same("~~~\nrow <!-- note -->\n~~~\n"),
        ),
        (
            "> ```\n> <!-- kept -->\n> ```\n",
            1,
            NESTED,
            same("```\n> <!-- kept -->\n```\n"),
        ),
        (
            "- item\n\n    ~~~\n    <!-- kept -->\n    ~~~\n",
            3,
            NESTED,
            same("- item\n\n   ~~~\n   <!-- kept -->\n   ~~~\n"),
        ),
        (
            "- ```\n  <!-- kept -->\n  ```\n",
            1,
            NESTED,
            same("- item\n  ```\n  <!-- kept -->\n  ```\n"),
        ),
        (
            "- ~~~\n  <!-- kept -->\n",
            1,
            NESTED,
            same("- item\n  ~~~\n  <!-- kept -->\n"),
        ),
        (
            "a\n1. ```\n   <!-- kept -->\n   ```\n",
            2,
            NESTED,
            same("a\n1. item\n   ```\n   <!-- kept -->\n   ```\n"),
        ),
        (
            "1. ~~~\n   <!-- kept -->\n",
            1,
            NESTED,
            same("1. item\n   ~~~\n   <!-- kept -->\n"),
        ),
        (
            "+ > 2)\t* ~~~sh\n>   <!-- kept -->\n>   ~~~\n",
            1,
            NESTED,
            (
                "+ > 2)\t* `sh`\n>   <!-- kept -->\n>   `sh`\n",
                "+ > 2)\t* `sh`\n>   \n>   `sh`\n",
            ),
        ),
    ] {
        assert_eq!(
            without_comments("doc.md", text.to_owned()),
            Err(refusal(line, form)),
            "{text:?}"
        );
        assert_eq!(
            without_comments("doc.md", control.to_owned()).as_deref(),
            Ok(shown),
            "{control:?}"
        );
        assert_eq!(
            without_comments("doc.rs", text.to_owned()).as_deref(),
            Ok(text),
            "{text:?}"
        );
        let fenced = format!("~~~\n{text}~~~\n");
        assert_eq!(
            without_comments("doc.md", fenced.clone()),
            Ok(fenced),
            "{text:?}"
        );
    }
    for text in [
        "-```\n",
        "+~~~\n",
        "1.```\n",
        "1234567890. ```\n",
        "1 ```\n",
        "- a ```\n",
    ] {
        assert_eq!(
            without_comments("doc.md", text.to_owned()).as_deref(),
            Ok(text),
            "{text:?}"
        );
    }
}

/// Document refusal takes precedence over the row's mark result. On each control the reader
/// returns a text, and the row holds or fails by its own mark.
#[test]
fn a_row_of_a_refused_document_fails_with_the_refusal_and_its_control_is_read() {
    let tree = Tree::new();
    let row = "| `shown` | page | late | report | none |";
    let cell = r#"[{"cells": "shown", "cell": 2}]"#;
    let late = r#", "equals": "late""#;
    for (name, text, region, keys, line, form) in [
        (
            "opener.md",
            "a\n<!--\nb\n--> c <!-- d\ne\n".to_owned(),
            "[]",
            r#", "in": ["e"]"#,
            4,
            OPENER,
        ),
        (
            "trailing.md",
            "a\n<!--\nb\n--> DRAFT\n".to_owned(),
            "[]",
            r#", "out": ["DRAFT"]"#,
            4,
            TRAILING,
        ),
        (
            "spanned.md",
            "Use `<!--` and then `-->` here.\n".to_owned(),
            "[]",
            r#", "out": ["and then"]"#,
            1,
            SPANNED,
        ),
        (
            "fence.md",
            format!("~<!-- note -->~~\n{row}\n"),
            cell,
            late,
            1,
            FENCE,
        ),
        (
            "nested.md",
            "> ```\n> <!-- kept -->\n> ```\n\n<!-- hidden -->\nshown\n".to_owned(),
            "[]",
            r#", "in": ["hidden"]"#,
            1,
            NESTED,
        ),
        (
            "listed.md",
            "- ```\n  code\n  ```\n\n<!--\nhidden\n-->\nshown\n".to_owned(),
            "[]",
            r#", "in": ["hidden"]"#,
            1,
            NESTED,
        ),
        (
            "numbered.md",
            "intro\n1. ~~~\n   code\n   ~~~\n\n<!-- hidden -->\nshown\n".to_owned(),
            "[]",
            r#", "in": ["hidden"]"#,
            2,
            NESTED,
        ),
    ] {
        tree.write(name, text.as_bytes());
        failed_on(
            name,
            tree.row(&row_on(name, region, keys)),
            &[&refusal(line, form)],
        );
    }
    tree.write("trailing-control.md", b"a\n<!--\nb\n-->\nDRAFT\n");
    failed_on(
        "trailing-control.md",
        tree.row(&row_on(
            "trailing-control.md",
            "[]",
            r#", "out": ["DRAFT"]"#,
        )),
        &["key out \"DRAFT\": present in the region"],
    );
    tree.write(
        "spanned-control.md",
        b"Use `code` <!-- and then --> here.\n",
    );
    let keys = r#", "out": ["and then"], "in": ["`code`", "here."]"#;
    assert_eq!(tree.row(&row_on("spanned-control.md", "[]", keys)), NONE);
    let fenced = format!(
        "<!-- note -->\n{row}\n\n~~~\n{}\n~~~\n",
        row.replace("shown", "fenced")
    );
    tree.write("fence-control.md", fenced.as_bytes());
    assert_eq!(tree.row(&row_on("fence-control.md", cell, late)), NONE);
    let text = tree
        .document("fence-control.md")
        .expect("the control reads");
    let ids: Vec<String> = table_lines(&text).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, ["shown"]);
    tree.write(
        "nested-control.md",
        b"```\n> <!-- kept -->\n```\n\n<!-- hidden -->\nshown\n",
    );
    let kept = r#", "in": ["<!-- kept -->", "shown"]"#;
    assert_eq!(tree.row(&row_on("nested-control.md", "[]", kept)), NONE);
    failed_on(
        "nested-control.md",
        tree.row(&row_on("nested-control.md", "[]", r#", "in": ["hidden"]"#)),
        &[&absent("hidden")],
    );
    for (name, text) in [
        (
            "listed-control.md",
            "- item\n\n  ```\n  code\n  ```\n\n<!--\nhidden\n-->\nshown\n",
        ),
        (
            "numbered-control.md",
            "intro\n1. item\n   ~~~\n   code\n   ~~~\n\n<!-- hidden -->\nshown\n",
        ),
    ] {
        tree.write(name, text.as_bytes());
        let kept = r#", "in": ["code", "shown"]"#;
        assert_eq!(tree.row(&row_on(name, "[]", kept)), NONE, "{name}");
        failed_on(
            name,
            tree.row(&row_on(name, "[]", r#", "in": ["hidden"]"#)),
            &[&absent("hidden")],
        );
    }
}
